//! Module-tree reachability evidence for changed Rust files (#4435).
//!
//! The layout rule alone decides too much: any file under `src/` (or below a
//! declared crate root outside `src/`) seeded diff probes even when no `mod`
//! names it, so rustc never compiles it; and the out-of-line modules of an
//! external crate root (`[lib] path = "../shared/lib.rs"`) never seeded,
//! because their nearest manifest is not the declaring package.
//!
//! This pass walks the module tree of the packages that could compile a
//! changed file, from every Cargo target root, following `mod`, `#[path]` and
//! literal `include!` edges, and records these facts on the source-role
//! context:
//!
//! - **orphans**: the owning package's walk is complete and does not reach
//!   the file, so no target compiles it. It seeds no probes.
//! - **external module sources**: a package whose `[lib]`/`[[bin]]` root sits
//!   outside its own directory reaches the file from that root, or the
//!   owning package's production root reaches it through `#[path]` from
//!   outside `src/` (#15264). It seeds.
//! - **benchmark modules**: a `src/` file that only the package's own
//!   evidence roots compile, beside a `[[bench]]` root declared there
//!   (#21212). It is benchmark code and seeds no probes.
//! - **unresolved routes**: no resolved edge reaches the file, but a `mod`
//!   the owning package's walk meets has an unresolved `#[path]` that spells
//!   it (`#[cfg_attr(unix, path = "unix.rs")] mod sys;`), directly or through
//!   that target's own children. It seeds, and the run names the
//!   declaration, because ripr composes no module context for the file.
//!
//! Unknown never proves absence. A walk that meets an edge the scan cannot
//! resolve (dynamic `#[path]`, `cfg_if!`-wrapped declarations, a parse error,
//! the file bound) is incomplete, and the package keeps the layout rule. An
//! orphan verdict additionally needs every Rust file in the workspace to scan
//! completely, since another package can reach into this one through
//! `#[path]`, `include!` or a macro that expands to either.
//!
//! Not modeled, as in rust-analyzer's module discovery without expansion: an
//! attribute or derive macro, or a statement-position macro call, that emits
//! a `#[path]` module; a package outside the workspace root whose target
//! path points into it; and case-insensitive path matching. Each would need
//! a file-level edge no Rust source in the workspace spells.
//! Roots are over-collected on purpose (every declared target, and every
//! autodiscovered one except the targets a manifest's `autotests`,
//! `autobenches`, `autoexamples` (#6965), `autobins` or `autolib` (#15877)
//! `= false` turns off): an
//! extra root can only reach more files, which keeps a verdict of
//! "unreached" conservative.
//!
//! The pass runs only over the files the caller names (the changed files
//! for the diff loop, the finding anchors for the LSP partition), so both
//! surfaces reach the same verdict for the same file and neither pays for
//! packages the diff never touched.

use crate::analysis::committed_source::{is_dir_at, is_file_at, read_dir_at};
use crate::analysis::facts::cfg_predicates::cfg_attribute_decided_with_atoms_off;
use crate::analysis::facts::member_crates::manifest_target_key_active_for_plain_host_test;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use rayon::prelude::*;

use super::cargo_targets::{
    collect_explicit_paths, declared_targets_from_manifest, lexical, nearest_manifest_dir,
    normalize, owning_package_dir,
};
use super::source_role::SourceRoleContext;
use crate::analysis::seam_cache::{
    MODULE_TREE_SCAN_CACHE_MAX_ENTRIES, RepoModuleTreeScanCache, module_tree_scan_key,
};
use crate::analysis::syntax::{
    RustModuleTreeEdge, RustModuleTreeScan, rust_module_tree_edges, rust_module_tree_scan,
};

/// Files one package walk may visit before it stops and reports itself
/// incomplete.
const MAX_WALK_FILES: usize = 20_000;

/// Queue length up to which the walk picks the entry nearest its target.
const DIRECTED_QUEUE_LIMIT: usize = 512;

/// Unscanned files one read-ahead round reads and scans on the rayon
/// workers. A round costs about one parse of wall time; the files it scans
/// that the walk never expands are the only waste.
const READ_AHEAD_FILES: usize = 16;

/// Reads ahead the walk may hold without having expanded them. Every
/// other parse is an expansion, so a walk parses at most
/// `MAX_WALK_FILES + MAX_PENDING_READ_AHEAD` files however many siblings it
/// queues and never reaches.
const MAX_PENDING_READ_AHEAD: usize = 512;

/// Files a library walk reads before it parses them together. Bounds the
/// source text one round holds.
const LIBRARY_WAVE_FILES: usize = 512;

/// How a reached file anchors its own default `mod name;` children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ChildAnchor {
    /// Crate roots, `mod.rs` files and files loaded through `#[path]`:
    /// children live beside the file. rustc makes a `#[path]` file a
    /// directory owner, so its `mod child;` resolves to `<dir>/child.rs`,
    /// never `<dir>/<stem>/child.rs` (#15877).
    Directory,
    /// Ordinary module files: children live under `<dir>/<stem>/`.
    Stem,
    /// Files pasted in by `include!`: their `mod name;` declarations resolve
    /// against the including module, which this walk does not model, so any
    /// such declaration makes the walk incomplete. Their `#[path]` and
    /// `include!` edges are still followed.
    Included,
}

/// Where a search found a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    /// Reached from a `[lib]` or `[[bin]]` root.
    Production,
    /// Reached only from a test, bench, example or build-script root.
    Evidence,
}

/// One package's module-tree walk, explored lazily.
///
/// A declared file is usually a few `mod` hops below its crate root, so the
/// walk searches toward each asked-for file (the pending entry sharing the
/// longest path prefix with it goes first) and stops when it is found. Only
/// a file the walk cannot find costs a full traversal, and the explored
/// state carries over to the next file asked about. Production roots are
/// exhausted before evidence roots, except when the asked-for file sits
/// under the package's `tests/`, `benches/` or `examples/`: those searches
/// drain evidence first and stop on a hit, falling back to the production
/// walk only when evidence does not reach the file or a `#[path]` /
/// `include!` load edge was seen. A file found in the evidence phase after
/// production was exhausted is unreachable from production; when evidence
/// ran first, a later production reach upgrades the origin.
#[derive(Debug)]
struct PackageWalk {
    /// Pending `(file, anchor)` entries for the current phase.
    queue: Vec<(PathBuf, ChildAnchor)>,
    /// Roots of the other phase, queued once the current phase is exhausted.
    /// Production-first walks store evidence here; an evidence-first search
    /// for a `tests/` / `benches/` / `examples/` target stores production.
    /// Entries keep their child anchors so a fallback does not re-home a
    /// `#[path]` / `include!` leftover as a crate root.
    other_phase_roots: Option<(Origin, Vec<(PathBuf, ChildAnchor)>)>,
    phase: Origin,
    /// Package directory this walk was built from, used to recognize
    /// `tests/` / `benches/` / `examples/` targets. `None` for a route walk
    /// seeded from `#[path]` / `include!` files.
    package_dir: Option<PathBuf>,
    /// Set when this walk expands a `#[path]`, `include!`, or unresolved
    /// `#[path]` edge. An evidence-first hit then falls back to production.
    seen_load_edge: bool,
    /// Entries already expanded in the current phase. The anchor is part of
    /// the key: a file reached both as `mod foo;` and through `#[path]`
    /// resolves its children under both directories.
    visited: BTreeSet<(PathBuf, ChildAnchor)>,
    /// Every reached file with the origin that reached it. Production
    /// overwrites Evidence, so a later production reach wins when evidence
    /// ran first.
    reached: BTreeMap<PathBuf, Origin>,
    production_roots: BTreeSet<PathBuf>,
    production_root_read: bool,
    /// Parsed module-tree scans, so the evidence phase re-parses nothing.
    scans: BTreeMap<PathBuf, Option<RustModuleTreeScan>>,
    /// Reads of queued files scanned ahead of the walk. A file moves into
    /// `scans` only when the walk expands it, exactly where a sequential
    /// read would have happened, so the walk limit and completeness see
    /// the same sequence either way.
    read_ahead: BTreeMap<PathBuf, ModuleRead>,
    /// `MAX_PENDING_READ_AHEAD`, lowered by tests.
    pending_read_ahead_limit: usize,
    /// False once any edge could not be resolved.
    complete: bool,
    /// Out-of-line `mod` declarations with an unresolved `#[path]` that the
    /// walk met, with the literal targets they spell.
    unresolved_paths: Vec<UnresolvedPath>,
    /// Whether an unresolved declaration's spelled targets are walked like
    /// `#[path]` edges. Only the walk that asks whether such a declaration
    /// could be a file's route does this; a package walk never does, so its
    /// verdicts rest on resolved edges alone.
    follow_unresolved_paths: bool,
    /// Whether the walk stays inside the workspace: a file outside it is not
    /// read (not even probed) and leaves the walk incomplete. The walk of a
    /// shadowed integration-test root sets this (#19642): Cargo builds none
    /// of that tree, so looking at a file it names outside the workspace
    /// would be an input no build has.
    workspace_only: bool,
    /// For a route walk: which entry of the owning walk's
    /// `unresolved_paths` each queued entry descends from. Visits are shared
    /// across declarations, so the walk stays linear in the tree it reads.
    route_tags: BTreeMap<(PathBuf, ChildAnchor), usize>,
    /// For a route walk: the declaration each reached file descends from.
    reached_tags: BTreeMap<PathBuf, usize>,
    /// One lazily explored route walk seeded with every unresolved
    /// declaration's targets, kept so later asked-for files reuse it.
    route_walk: Option<Box<PackageWalk>>,
}

/// One `mod` declaration with an unresolved `#[path]`, as a package walk met
/// it.
#[derive(Clone, Debug)]
struct UnresolvedPath {
    /// The declaring file, anchored like every walked path.
    declaring_file: PathBuf,
    line: usize,
    /// The declared module name; with the line it tells apart two
    /// declarations written on one line.
    name: String,
    /// The literal targets its attributes spell, resolved against the
    /// declaring file's directory, and its default-resolution targets, each
    /// with the anchor its own children resolve under.
    targets: Vec<(PathBuf, ChildAnchor)>,
}

/// Records module-tree evidence for `candidates` (workspace-relative Rust
/// paths) on `context`. See the module docs for the two recorded facts.
///
/// Returns, for each candidate reached through an external crate root, the
/// root prefix of every declaring package (`/`-separated with a trailing
/// `/`, empty for the workspace root), so diff scoping keeps all of their
/// tests.
pub(crate) fn apply_module_graph_evidence<'a, I>(
    workspace_root: &Path,
    context: &mut SourceRoleContext,
    candidates: I,
) -> BTreeMap<PathBuf, BTreeSet<String>>
where
    I: IntoIterator<Item = &'a Path>,
{
    module_graph_evidence(workspace_root, context, candidates, false)
}

/// [`apply_module_graph_evidence`] with every walk kept inside the
/// workspace: a file above the root that a target or another file names is
/// not read, and the walk that met it proves nothing unreached. For
/// questions a run asks only because an unbuilt shadowed test root exists
/// (#19642), so that root's presence adds no input from outside the root.
pub(crate) fn apply_module_graph_evidence_inside_workspace<'a, I>(
    workspace_root: &Path,
    context: &mut SourceRoleContext,
    candidates: I,
) -> BTreeMap<PathBuf, BTreeSet<String>>
where
    I: IntoIterator<Item = &'a Path>,
{
    module_graph_evidence(workspace_root, context, candidates, true)
}

fn module_graph_evidence<'a, I>(
    workspace_root: &Path,
    context: &mut SourceRoleContext,
    candidates: I,
    workspace_only: bool,
) -> BTreeMap<PathBuf, BTreeSet<String>>
where
    I: IntoIterator<Item = &'a Path>,
{
    let package_walk = |dir: &Path| {
        PackageWalk::new(workspace_root, dir).map(|mut walk| {
            walk.workspace_only = workspace_only;
            walk
        })
    };
    let mut external_packages = BTreeMap::new();
    let mut walks = BTreeMap::new();
    let mut listing: Option<Option<WorkspaceListing>> = None;
    let mut member_packages: Option<BTreeSet<PathBuf>> = None;
    let mut external_declarers: Option<(BTreeSet<PathBuf>, bool)> = None;
    let mut escaping: Option<Option<EscapingReach>> = None;
    let mut resolved_escaping: Option<Option<EscapingReach>> = None;
    for candidate in candidates {
        if candidate.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let relative = normalize(candidate);
        let anchored = lexical(&normalize(&workspace_root.join(&relative)));
        // A symlinked module directory reaches the file under another
        // spelling, so the walk also matches the canonical path.
        let mut targets = vec![anchored.clone()];
        if let Ok(canonical) = std::fs::canonicalize(&anchored)
            && canonical != anchored
        {
            targets.push(canonical);
        }
        // The layout owner (nearest `src`/`tests`/`benches`/`examples`
        // parent) and the nearest manifest differ for a package nested in
        // such a directory (`tests/harness/Cargo.toml`); both are asked.
        // Every ancestor package is asked too: its root may reach the file
        // through plain `mod` edges across a nested manifest
        // (`mod inner;` beside `inner/Cargo.toml`).
        let absolute = workspace_root.join(&relative);
        let owners = [
            owning_package_dir(workspace_root, &absolute),
            nearest_manifest_dir(workspace_root, &absolute),
        ]
        .into_iter()
        .flatten()
        .chain(ancestor_manifest_dirs(workspace_root, &absolute))
        .map(|dir| lexical(&normalize(&dir)))
        .collect::<BTreeSet<_>>();
        let mut owner_proves_unreached = true;
        let mut owner_walked = false;
        let mut reached = false;
        let mut owner_reaches_production = false;
        // #21212: whether every owning walk that reached the file did so from
        // evidence roots alone, with no unresolved edge on the way.
        let mut owner_reach_is_evidence = true;
        for dir in &owners {
            let walk = match walks
                .entry(dir.clone())
                .or_insert_with(|| package_walk(dir))
            {
                Ok(walk) => walk,
                Err(reason) => {
                    owner_proves_unreached &= *reason == UnwalkedManifest::VirtualWorkspace;
                    continue;
                }
            };
            owner_walked = true;
            match walk.find(workspace_root, &targets) {
                Some(Origin::Production) => {
                    owner_reaches_production = true;
                    break;
                }
                // Compiled from a test root: never an orphan, but an external
                // root may still reach it as production.
                Some(Origin::Evidence) => {
                    owner_proves_unreached = false;
                    owner_reach_is_evidence &= walk.proves_unreached();
                    reached = true;
                }
                None => {
                    owner_reach_is_evidence &= walk.proves_unreached();
                    owner_proves_unreached &= walk.proves_unreached();
                }
            }
        }
        if owner_reaches_production {
            // #15264: the owning package's own root reaches a file outside
            // its layout directories (`#[path = "../impl/price.rs"]` from
            // `src/lib.rs`). The layout rule reads such a file as evidence,
            // so record the reach or a real production change seeds nothing
            // and the run reads "no changed behavior". A file under `src/`
            // already seeds; recording it changes nothing.
            context.declared_production_sources.insert(relative);
            continue;
        }
        // Only a package walk can prove a file unreached.
        owner_proves_unreached &= owner_walked;
        let compiled_as_evidence_only = reached && owner_reach_is_evidence;

        // A package whose production root sits outside its own directory
        // can reach a file no layout or owning manifest attributes to it:
        // below the root's directory, or anywhere through `#[path]` and
        // `include!`. Such packages are rare, so each one is asked.
        let listing = listing.get_or_insert_with(|| list_workspace(workspace_root));
        let (declarers, declarers_listed) = external_declarers
            .get_or_insert_with(|| external_root_declarers(workspace_root, listing.as_ref()))
            .clone();
        let mut declarers_prove_unreached = declarers_listed;
        let mut declaring_packages = BTreeSet::new();
        let mut reached_as_external_production = false;
        for package_dir in &declarers {
            let Ok(walk) = walks
                .entry(package_dir.clone())
                .or_insert_with(|| package_walk(package_dir))
            else {
                declarers_prove_unreached = false;
                continue;
            };
            match walk.find(workspace_root, &targets) {
                // Only a package the seam-cache discovery also knows (a
                // workspace member outside skipped directories) is granted
                // the file; any other reach just blocks the verdict.
                Some(Origin::Production)
                    if member_packages
                        .get_or_insert_with(|| member_package_dirs(workspace_root))
                        .contains(package_dir) =>
                {
                    declaring_packages.insert(package_dir.clone());
                }
                Some(Origin::Production) => {
                    declarers_prove_unreached = false;
                    reached_as_external_production = true;
                    reached = true;
                }
                // Reached only from a test, bench or example root: compiled,
                // just not as production. No grant, and no orphan.
                Some(Origin::Evidence) => {
                    declarers_prove_unreached = false;
                    reached = true;
                }
                None => declarers_prove_unreached &= walk.proves_unreached(),
            }
        }
        if !declaring_packages.is_empty() {
            let prefixes = declaring_packages
                .iter()
                .filter_map(|package_dir| package_prefix(workspace_root, package_dir))
                .collect::<BTreeSet<_>>();
            if !prefixes.is_empty() {
                external_packages.insert(relative.clone(), prefixes);
            }
            context.declared_production_sources.insert(relative);
        } else if owner_proves_unreached
            && declarers_prove_unreached
            && escaping
                .get_or_insert_with(|| {
                    listing.as_ref().and_then(|listing| {
                        EscapingReach::scan(workspace_root, listing, workspace_only)
                    })
                })
                .as_mut()
                .is_some_and(|reach| reach.proves_unreached(workspace_root, &targets))
        {
            context.module_graph_orphans.insert(relative);
        } else if compiled_as_evidence_only
            && !reached_as_external_production
            && is_module_beside_a_declared_bench(workspace_root, context, &relative)
            && !resolved_escaping
                .get_or_insert_with(|| {
                    listing.as_ref().and_then(|listing| {
                        EscapingReach::scan_resolved(workspace_root, listing, workspace_only)
                    })
                })
                .as_mut()
                .is_none_or(|reach| reach.walk.find(workspace_root, &targets).is_some())
        {
            // A module of a benchmark is benchmark code, like the
            // `[[bench]]` root that declares it (#21212).
            context.declared_bench_targets.insert(relative);
        } else if !reached {
            // No resolved edge reaches the file. The owners' walks are
            // exhausted, so every unresolved `#[path]` they could meet is
            // recorded; one that spells a route to the file is named.
            let route = owners.iter().find_map(|dir| {
                walks
                    .get_mut(dir)?
                    .as_mut()
                    .ok()?
                    .unresolved_route_to(workspace_root, &targets)
            });
            // A resolved `#[path]` or `include!` in another package can still
            // compile the file with a context of its own.
            let reached_from_outside = route.is_some()
                && resolved_escaping
                    .get_or_insert_with(|| {
                        listing.as_ref().and_then(|listing| {
                            EscapingReach::scan_resolved(workspace_root, listing, workspace_only)
                        })
                    })
                    .as_mut()
                    .is_some_and(|reach| reach.walk.find(workspace_root, &targets).is_some());
            if let Some((declaring_file, line)) = route.filter(|_| !reached_from_outside) {
                // A declaring file outside the workspace is named by its file
                // name, never by an absolute path.
                let declaring_file =
                    match declaring_file.strip_prefix(lexical(&normalize(workspace_root))) {
                        Ok(relative) => relative.to_path_buf(),
                        Err(_) => {
                            PathBuf::from("…").join(declaring_file.file_name().unwrap_or_default())
                        }
                    };
                context
                    .module_graph_unresolved_routes
                    .insert(relative, (declaring_file, line));
            }
        }
    }
    scan_store(workspace_root).flush();
    external_packages
}

/// Whether `relative` is a `src/` file at or below the directory of a
/// `[[bench]]` root its own package declares there (`[[bench]] path =
/// "src/bench.rs"`), in a package with no other evidence root that could be
/// what compiles it: no build script and no `[[test]]` in that directory.
/// The layout rule reads such a file as production; `benches/` files never
/// need the question.
fn is_module_beside_a_declared_bench(
    workspace_root: &Path,
    context: &SourceRoleContext,
    relative: &Path,
) -> bool {
    let owner = |file: &Path| owning_package_dir(workspace_root, &workspace_root.join(file));
    let Some(package) = owner(relative) else {
        return false;
    };
    let same_package = |file: &&PathBuf| owner(file).as_ref() == Some(&package);
    super::source_role::classify_with(relative, context).seeds_production_findings()
        && !context.build_scripts.iter().any(|file| same_package(&file))
        && context
            .declared_bench_targets
            .iter()
            .filter(same_package)
            .filter_map(|bench| bench.parent())
            .any(|directory| {
                relative.starts_with(directory)
                    && !context
                        .declared_test_targets
                        .iter()
                        .filter(same_package)
                        .any(|test| test.starts_with(directory))
            })
}

/// Whether the escaping scan skips `dir`: VCS metadata, and Cargo's build
/// output (`target` beside a manifest). Anything else is scanned, so a
/// source module that happens to be named `node_modules` or sits in a
/// `target` directory no manifest owns is still seen.
fn escaping_scan_skips(dir: &Path) -> bool {
    match dir.file_name().and_then(|name| name.to_str()) {
        Some(".git") => true,
        Some("target") => dir
            .parent()
            .is_some_and(|parent| is_file_at(&parent.join("Cargo.toml"))),
        _ => false,
    }
}

/// Directory entries the escaping scan may visit before it gives up.
const MAX_ESCAPING_SCAN_ENTRIES: usize = 200_000;

/// Every Rust file, package manifest and symlink under the workspace root.
#[derive(Debug)]
struct WorkspaceListing {
    rust_files: Vec<PathBuf>,
    manifest_dirs: Vec<PathBuf>,
    /// Canonical targets of every symlink in the workspace.
    symlink_targets: Vec<PathBuf>,
    /// Where each of those symlinks sits, in the same order.
    symlink_paths: Vec<PathBuf>,
}

/// Complete manifest-directory inventory for negative target-identity checks.
/// Reuse the bounded module-graph listing, including normally skipped source
/// directories and the committed-source missing-file guard. A symlink can
/// hide another manifest owner or give a Rust file another spelling, so the
/// inventory is closed only when every symlink is inert for it (#17451):
/// see [`symlink_is_inert_for_rust_targets`].
///
/// Directories are returned relative to `workspace_root` (the root itself is
/// the empty path), never in the listing's internal spelling. That spelling
/// is forward-slashed (`normalize`), which turns a Windows verbatim root
/// into a different, UNC-looking prefix; callers join the relative
/// directories onto their own `workspace_root` instead of reproducing it
/// (#19665). `None` when the listing is incomplete or a directory is not
/// below the root.
pub(crate) fn target_manifest_directories(workspace_root: &Path) -> Option<Vec<PathBuf>> {
    // A backslash is a separator only on Windows. Elsewhere `normalize`
    // would rewrite it into a different path, so the root is not
    // comparable and the inventory stays unknown.
    if !cfg!(windows) && workspace_root.to_string_lossy().contains('\\') {
        return None;
    }
    // A declared Cargo package may itself live below `target/`; generated
    // output exclusions cannot establish absence of an importable owner.
    let listing = list_workspace_including_targets(workspace_root, true)?;
    let lexical_root = lexical(&normalize(workspace_root));
    if !listing.symlink_targets.is_empty() {
        let canonical_root = std::fs::canonicalize(workspace_root).ok()?;
        let inert = listing
            .symlink_paths
            .iter()
            .zip(&listing.symlink_targets)
            .all(|(link, target)| {
                symlink_is_inert_for_rust_targets(
                    link,
                    target,
                    &listing,
                    &lexical_root,
                    &canonical_root,
                )
            });
        if !inert {
            return None;
        }
    }
    listing
        .manifest_dirs
        .iter()
        .map(|directory| {
            let relative = directory.strip_prefix(&lexical_root).ok()?;
            relative
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
                .then(|| relative.to_path_buf())
        })
        .collect()
}

/// The symlinks the bounded listings read, as text for the analysis cache
/// key (#17734): `None` for a complete listing without symlinks, so such a
/// workspace keeps its key.
///
/// [`target_manifest_directories`], [`covered_rust_source_manifest_dirs`],
/// [`standalone_packages_have_no_source_aliases`] and the orphan reach all
/// answer by the symlinks a listing finds, and a link can appear, go or be
/// retargeted with no listed file changing. This reads the widest of those
/// listings (build output included). Each resolved link contributes its
/// root-relative path, its canonical target (root-relative when inside the
/// root) and whether that target is a directory. A dangling link aliases
/// nothing and contributes nothing, as in the listings. An incomplete
/// listing is its own state: it leaves every such answer unknown whatever
/// the links are.
pub(crate) fn workspace_symlink_identity(workspace_root: &Path) -> Option<String> {
    let Some(listing) = list_workspace_including_targets(workspace_root, true) else {
        return Some("incomplete".to_string());
    };
    if listing.symlink_paths.is_empty() {
        return None;
    }
    let lexical_root = lexical(&normalize(workspace_root));
    let canonical_root = std::fs::canonicalize(workspace_root).ok();
    let mut lines: Vec<String> = listing
        .symlink_paths
        .iter()
        .zip(&listing.symlink_targets)
        .map(|(link, target)| {
            let link = link.strip_prefix(&lexical_root).unwrap_or(link);
            let inside = canonical_root
                .as_deref()
                .and_then(|root| target.strip_prefix(root).ok());
            let kind = if target.is_dir() { "dir" } else { "file" };
            match inside {
                Some(relative) => format!(
                    "{}\0in\0{}\0{kind}",
                    symlink_identity_spelling(link),
                    symlink_identity_spelling(relative)
                ),
                None => format!(
                    "{}\0out\0{}\0{kind}",
                    symlink_identity_spelling(link),
                    symlink_identity_spelling(target)
                ),
            }
        })
        .collect();
    lines.sort();
    Some(lines.join("\n"))
}

/// One path for [`workspace_symlink_identity`], spelled so two different
/// paths never share a spelling (#17938 review).
///
/// Components are split by the platform's own separators and joined with
/// `/`, so only a real separator becomes `/`. Inside a component, a byte
/// that is not printable ASCII, or is `%`, `/`, `\\` or NUL, is written as
/// `%XX` from the platform's encoded bytes: on Unix `a\\b` is one component
/// and must not read as `a/b`, and two non-UTF-8 names must not collapse to
/// one U+FFFD spelling. The encoded bytes are only comparable within one
/// build for one target, which the cache key already pins through its build
/// identity.
fn symlink_identity_spelling(path: &Path) -> String {
    let mut spelled = String::new();
    for (index, component) in path.components().enumerate() {
        if index > 0 && !spelled.ends_with('/') {
            spelled.push('/');
        }
        if matches!(component, std::path::Component::RootDir) {
            spelled.push('/');
            continue;
        }
        for &byte in component.as_os_str().as_encoded_bytes() {
            if byte.is_ascii_graphic() && !matches!(byte, b'%' | b'/' | b'\\') || byte == b' ' {
                spelled.push(char::from(byte));
            } else {
                spelled.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    spelled
}

/// Whether the symlink `link` with canonical `target` can neither hide a
/// manifest nor alias a Rust source from the complete including-targets
/// listing.
///
/// A file link's own name decides what Cargo reads through it
/// (`sub/Cargo.toml -> ../tmpl/sub.toml` is a package manifest,
/// `src/extra.rs -> ../notes/extra.txt` a Rust source), and neither name is
/// listed (#17720 review). So a file link is inert only when neither its own
/// name nor its target's is a manifest's or a Rust source's: the path through
/// `url/LICENSE-MIT -> ../LICENSE-MIT` names what a plain file there would,
/// which the listing never holds either (#20685).
///
/// The walk never follows symlinks, so a listed path has no symlink below
/// the root and its canonical spelling is the canonical root joined with its
/// relative path. A directory target inside the root (and outside any
/// `.git`) was therefore walked under its own spelling; when no listed
/// manifest or Rust file lies at or below it, every path through the link
/// names a file that is neither, so the link adds no manifest owner and no
/// spelling of a Rust file. ripgrep's `HomebrewFormula -> pkg/brew` is such a
/// link. A target outside the root, or a directory holding a manifest or Rust
/// file, keeps the inventory open.
fn symlink_is_inert_for_rust_targets(
    link: &Path,
    target: &Path,
    listing: &WorkspaceListing,
    lexical_root: &Path,
    canonical_root: &Path,
) -> bool {
    let Ok(relative) = target.strip_prefix(canonical_root) else {
        return false;
    };
    if relative
        .components()
        .any(|component| component.as_os_str() == ".git")
    {
        return false;
    }
    match std::fs::metadata(target) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(metadata) if metadata.is_file() => {
            return !names_manifest_or_rust_source(link) && !names_manifest_or_rust_source(target);
        }
        _ => return false,
    }
    let reaches = |listed: &PathBuf| {
        listed
            .strip_prefix(lexical_root)
            .is_ok_and(|listed| canonical_root.join(listed).starts_with(target))
    };
    !listing.manifest_dirs.iter().any(reaches) && !listing.rust_files.iter().any(reaches)
}

/// Whether `path` is named like a package manifest or a Rust source. ASCII
/// case is ignored, because a case-insensitive file system opens
/// `cargo.toml` as `Cargo.toml`.
pub(crate) fn names_manifest_or_rust_source(path: &Path) -> bool {
    path.file_name()
        .is_none_or(|name| name.eq_ignore_ascii_case("Cargo.toml"))
        || path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"))
}

/// Manifest directories in the requested Cargo workspaces when the bounded
/// path inventory is covered by the caller's index. A symlink can hide a
/// source or give it another spelling.
pub(crate) fn covered_rust_source_manifest_dirs(
    analysis_root: &Path,
    workspace_dirs: &BTreeSet<PathBuf>,
    indexed: impl Fn(&Path) -> bool,
) -> Option<Vec<PathBuf>> {
    let root = lexical(&normalize(analysis_root));
    let in_workspace = |relative: &Path| workspace_dirs.iter().any(|dir| relative.starts_with(dir));
    let listing = list_workspace(analysis_root)?;
    if !listing.symlink_targets.is_empty()
        || !listing.rust_files.iter().all(|file| {
            file.strip_prefix(&root)
                .is_ok_and(|relative| !in_workspace(relative) || indexed(relative))
        })
    {
        return None;
    }
    Some(
        listing
            .manifest_dirs
            .into_iter()
            .filter_map(|dir| dir.strip_prefix(&root).ok().map(Path::to_path_buf))
            .filter(|dir| in_workspace(dir))
            .collect(),
    )
}

/// A standalone package can autodiscover a symlink as a crate root even
/// though source discovery omits it. Inspect only the candidate packages
/// with the same entry limit and output exclusions as the workspace scan.
pub(crate) fn standalone_packages_have_no_source_aliases(
    analysis_root: &Path,
    packages: &BTreeSet<PathBuf>,
) -> bool {
    let root = lexical(&normalize(analysis_root));
    let directories = packages
        .iter()
        .filter(|package| {
            !package
                .ancestors()
                .skip(1)
                .any(|ancestor| packages.contains(ancestor))
        })
        .map(|package| root.join(package))
        .collect();
    list_workspace_from(false, directories)
        .is_some_and(|listing| listing.symlink_targets.is_empty())
}

/// Lists the workspace, or `None` when the listing is cut short or cannot
/// describe the tree the analysis reads: under a committed-source overlay,
/// a Rust file or manifest that exists only at `HEAD` is missing from the
/// working-tree listing.
fn list_workspace(workspace_root: &Path) -> Option<WorkspaceListing> {
    list_workspace_including_targets(workspace_root, false)
}

fn list_workspace_including_targets(
    workspace_root: &Path,
    include_targets: bool,
) -> Option<WorkspaceListing> {
    list_workspace_from(include_targets, vec![lexical(&normalize(workspace_root))])
}

/// Under a committed-source overlay the walk lists `HEAD`: a file deleted from
/// the working tree is listed, and an uncommitted one is not (#20777, #21936).
fn list_workspace_from(
    include_targets: bool,
    mut pending: Vec<PathBuf>,
) -> Option<WorkspaceListing> {
    let mut listing = WorkspaceListing {
        rust_files: Vec::new(),
        manifest_dirs: Vec::new(),
        symlink_targets: Vec::new(),
        symlink_paths: Vec::new(),
    };
    let mut visited_entries = 0usize;
    while let Some(dir) = pending.pop() {
        // A workspace root given as the current directory normalizes to the
        // empty path, which `read_dir` refuses; entries are still joined
        // onto `dir` so listed paths keep the spelling the walks use.
        let read_from = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir.as_path()
        };
        for entry in read_dir_at(read_from).ok()? {
            crate::analysis::cancellation::checkpoint().ok()?;
            visited_entries += 1;
            if visited_entries > MAX_ESCAPING_SCAN_ENTRIES {
                return None;
            }
            let entry = entry.ok()?;
            let path = dir.join(entry.file_name());
            let file_type = entry.file_type().ok()?;
            if file_type.is_symlink() {
                // A dangling link aliases nothing.
                if let Ok(target) = std::fs::canonicalize(&path) {
                    listing.symlink_targets.push(target);
                    listing.symlink_paths.push(lexical(&normalize(&path)));
                }
            } else if file_type.is_dir() {
                if !escaping_scan_skips(&path) || (include_targets && entry.file_name() != ".git") {
                    pending.push(path);
                }
            } else if !file_type.is_file() {
                // A FIFO, socket or device is never read: opening a FIFO
                // blocks forever (#17443). One named like a source file or
                // manifest leaves the listing incomplete, because its
                // committed content may still declare another file, and an
                // incomplete listing refuses the orphan verdict.
                if path.file_name().is_some_and(|name| name == "Cargo.toml")
                    || path.extension().and_then(|ext| ext.to_str()) == Some("rs")
                {
                    return None;
                }
            } else if path.file_name().is_some_and(|name| name == "Cargo.toml") {
                listing.manifest_dirs.push(lexical(&normalize(&dir)));
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                listing.rust_files.push(lexical(&normalize(&path)));
            }
        }
    }
    Some(listing)
}

/// Directories between `file` and the workspace root (inclusive) that hold
/// a `Cargo.toml`, on disk or at `HEAD`.
fn ancestor_manifest_dirs(workspace_root: &Path, file: &Path) -> Vec<PathBuf> {
    let root = lexical(&normalize(workspace_root));
    let file = lexical(&normalize(file));
    file.ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(&root))
        .filter(|dir| {
            !matches!(
                read_source(workspace_root, &dir.join("Cargo.toml")),
                SourceRead::Absent
            )
        })
        .map(Path::to_path_buf)
        .collect()
}

/// Package directories the seam-cache manifest discovery reports.
fn member_package_dirs(workspace_root: &Path) -> BTreeSet<PathBuf> {
    crate::analysis::seam_cache::workspace_manifest_dir_prefixes(workspace_root)
        .into_iter()
        .map(|prefix| lexical(&normalize(&workspace_root.join(&prefix))))
        .collect()
}

/// What reaches files from outside the walks a verdict asks: every
/// `#[path]` and `include!` edge declared anywhere in the workspace, walked
/// with its own `mod` children, and every symlink, which gives a file a
/// second spelling some package may compile it under.
///
/// A package's walk never sees another package reaching into it
/// (`#[path = "../../b/src/proto/mod.rs"]` in crate `a`, a build script that
/// `include!`s a sibling's source, or `a/src/shared -> ../../common/src/shared`),
/// so an orphan verdict also requires that none of these reaches the file.
/// This is built once, and only when an orphan verdict is about to be
/// recorded.
#[derive(Debug)]
struct EscapingReach {
    /// A walk seeded with every `#[path]`/`include!` target.
    walk: PackageWalk,
    /// Canonical targets of every symlink in the workspace.
    symlink_targets: Vec<PathBuf>,
}

impl EscapingReach {
    /// Scans every listed Rust file, or `None` when any of them cannot be
    /// scanned completely. Files a symlinked directory reaches are not
    /// listed; the symlink alias covers them.
    fn scan(
        workspace_root: &Path,
        listing: &WorkspaceListing,
        workspace_only: bool,
    ) -> Option<Self> {
        Self::scan_edges(workspace_root, listing, true, workspace_only)
    }

    /// Like [`Self::scan`], but walks the resolved edges even when some
    /// file scans incompletely. It can show a file reached from outside the
    /// asked walks, never that one is unreached.
    fn scan_resolved(
        workspace_root: &Path,
        listing: &WorkspaceListing,
        workspace_only: bool,
    ) -> Option<Self> {
        Self::scan_edges(workspace_root, listing, false, workspace_only)
    }

    fn scan_edges(
        workspace_root: &Path,
        listing: &WorkspaceListing,
        require_complete: bool,
        workspace_only: bool,
    ) -> Option<Self> {
        let mut roots = Vec::new();
        let shadowed_trees = shadowed_test_root_trees(
            workspace_root,
            listing.rust_files.iter().map(PathBuf::as_path),
        )
        .into_iter()
        .flatten()
        .collect::<BTreeSet<_>>();
        let mut package_walks = BTreeMap::new();
        let mut external_declarers = None;
        for file in &listing.rust_files {
            let source = match read_source(workspace_root, file) {
                SourceRead::Text(source) => source,
                // rustc refuses a source file that is not UTF-8, so the file
                // compiles nothing and declares no edge, wherever it is
                // loaded from (#20777). An unrelated package's stray file no
                // longer decides whether another package's file is compiled.
                SourceRead::Absent | SourceRead::NotUtf8 => continue,
                SourceRead::Unreadable => return None,
            };
            // Without a macro call, a `path` or an `include`, a file can
            // neither declare an escaping edge nor hide one.
            if !source.contains('!') && !source.contains("path") && !source.contains("include") {
                continue;
            }
            // A shadowed integration-test root is never built as a target,
            // so the edges it and the files only it loads declare load
            // nothing (#19642). A tree file a package's own targets also
            // load (`mod bridge;` in `src/lib.rs`) is compiled there, and
            // its edges stay; so do those of a file no package walk can
            // rule out. A file another package loads through an escaping
            // edge is reached by this scan's walk, which follows its edges
            // from there.
            if shadowed_trees.contains(file)
                && !package_target_may_load(
                    workspace_root,
                    listing,
                    file,
                    &mut package_walks,
                    &mut external_declarers,
                )
            {
                continue;
            }
            let scan = scan_store(workspace_root).scan(&source);
            // Any unresolved construct (a dependency's item macro can expand
            // to `#[path = "../../b/src/x.rs"] mod x;` without spelling it)
            // leaves every verdict unknown.
            if require_complete && !scan.complete {
                return None;
            }
            let directory = file.parent().map(Path::to_path_buf).unwrap_or_default();
            for edge in scan.edges {
                match edge {
                    RustModuleTreeEdge::Path(target) => {
                        roots.push((lexical(&directory.join(target)), ChildAnchor::Directory));
                    }
                    RustModuleTreeEdge::InlinePath { inline, path } => {
                        // An item-level loader's target is one file: seed
                        // the base the declaring file's layout names
                        // (#19984), not both, or a decoy at the other base
                        // would block every orphan verdict for it.
                        let anchor = if inline.is_empty() {
                            ChildAnchor::Directory
                        } else {
                            inline_seed_anchor(file)
                        };
                        for target in block_path_targets(file, &directory, anchor, &inline, &path) {
                            roots.push((target, ChildAnchor::Directory));
                        }
                    }
                    RustModuleTreeEdge::BlockPath { inline, path } => {
                        // This scan does not know how the file is loaded, so
                        // a block inside an inline module seeds both places
                        // its directory can be (#19984).
                        let anchor = if inline.is_empty() {
                            ChildAnchor::Directory
                        } else {
                            ChildAnchor::Included
                        };
                        for target in block_path_targets(file, &directory, anchor, &inline, &path) {
                            roots.push((target, ChildAnchor::Directory));
                        }
                    }
                    RustModuleTreeEdge::Include(target) => {
                        roots.push((lexical(&directory.join(target)), ChildAnchor::Included));
                    }
                    RustModuleTreeEdge::Default { .. }
                    | RustModuleTreeEdge::UnresolvedPath { .. } => {}
                }
            }
        }
        let mut walk = PackageWalk::from_loaded_files(roots);
        walk.workspace_only = workspace_only;
        Some(Self {
            walk,
            symlink_targets: listing.symlink_targets.clone(),
        })
    }

    /// Whether nothing outside the asked walks reaches any of `targets`.
    fn proves_unreached(&mut self, workspace_root: &Path, targets: &[PathBuf]) -> bool {
        let aliased = targets.iter().any(|target| {
            let canonical = std::fs::canonicalize(target).unwrap_or_else(|_| target.clone());
            self.symlink_targets
                .iter()
                .any(|link| canonical.starts_with(link))
        });
        !aliased && self.walk.find(workspace_root, targets).is_none() && self.walk.complete
    }
}

/// Whether a target of a package that could own `file` (an ancestor
/// manifest, or a package whose crate root sits outside its own directory)
/// loads it, or may: a manifest that cannot be read and a walk that cannot
/// prove the file unreached both count as a load. A shadowed
/// integration-test root is no target, so a file only it names is not
/// loaded. `file` is anchored at the workspace root.
fn package_target_may_load(
    workspace_root: &Path,
    listing: &WorkspaceListing,
    file: &Path,
    walks: &mut BTreeMap<PathBuf, Result<PackageWalk, UnwalkedManifest>>,
    external_declarers: &mut Option<(BTreeSet<PathBuf>, bool)>,
) -> bool {
    let (declarers, declarers_listed) = external_declarers
        .get_or_insert_with(|| external_root_declarers(workspace_root, Some(listing)))
        .clone();
    if !declarers_listed {
        return true;
    }
    let target = [file.to_path_buf()];
    ancestor_manifest_dirs(workspace_root, file)
        .into_iter()
        .map(|dir| lexical(&normalize(&dir)))
        .chain(declarers)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .any(|dir| {
            // Asked only because a shadowed tree exists, so the walk stays
            // inside the workspace; a load it cannot follow there leaves it
            // incomplete, which counts as a load.
            match walks.entry(dir.clone()).or_insert_with(|| {
                PackageWalk::new(workspace_root, &dir).map(|mut walk| {
                    walk.workspace_only = true;
                    walk
                })
            }) {
                Ok(walk) => {
                    walk.find(workspace_root, &target).is_some() || !walk.proves_unreached()
                }
                Err(UnwalkedManifest::VirtualWorkspace) => false,
                Err(UnwalkedManifest::Unknown) => true,
            }
        })
}

/// Workspace-relative package root prefix of an anchored package directory.
fn package_prefix(workspace_root: &Path, package_dir: &Path) -> Option<String> {
    let relative = package_dir
        .strip_prefix(lexical(&normalize(workspace_root)))
        .ok()?
        .to_string_lossy()
        .replace('\\', "/");
    Some(if relative.is_empty() {
        relative
    } else {
        format!("{relative}/")
    })
}

/// Every package in the workspace with a target path (library, binary,
/// test, bench, example or build script) outside its own directory.
///
/// Packages come from the full workspace listing, so a package under a
/// directory other discovery skips (`fixtures/`) is still asked. Without a
/// listing the seam-cache manifest discovery supplies the grants, and the
/// second value is false: that set may be missing a declarer.
fn external_root_declarers(
    workspace_root: &Path,
    listing: Option<&WorkspaceListing>,
) -> (BTreeSet<PathBuf>, bool) {
    let package_dirs = match listing {
        Some(listing) => listing.manifest_dirs.clone(),
        None => member_package_dirs(workspace_root).into_iter().collect(),
    };
    let mut declarers = BTreeSet::new();
    for package_dir in package_dirs {
        let Ok((manifest_text, manifest)) = read_manifest(workspace_root, &package_dir) else {
            continue;
        };
        if production_roots(workspace_root, &manifest, &package_dir)
            .iter()
            .chain(&evidence_roots(
                workspace_root,
                &manifest,
                &manifest_text,
                &package_dir,
            ))
            .any(|root| !root.starts_with(&package_dir))
        {
            declarers.insert(package_dir);
        }
    }
    (declarers, listing.is_some())
}

/// A virtual workspace compiles nothing. An unreadable or unrecognized
/// manifest cannot establish that a source is unreached.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UnwalkedManifest {
    VirtualWorkspace,
    Unknown,
}

/// Read through the same committed-source view as the module files. Return
/// the reason a walk is unavailable so each candidate can reuse that decision.
fn read_manifest(
    workspace_root: &Path,
    package_dir: &Path,
) -> Result<(String, toml::Value), UnwalkedManifest> {
    let SourceRead::Text(text) = read_source(workspace_root, &package_dir.join("Cargo.toml"))
    else {
        return Err(UnwalkedManifest::Unknown);
    };
    #[cfg(test)]
    tests::MANIFEST_PARSES.with(|count| count.set(count.get() + 1));
    let value =
        toml::from_str::<toml::Value>(&text).map_err(|_parse_error| UnwalkedManifest::Unknown)?;
    if value.get("package").is_some() {
        Ok((text, value))
    } else if value.get("workspace").is_some() && value.get("project").is_none() {
        Err(UnwalkedManifest::VirtualWorkspace)
    } else {
        // Cargo still builds a legacy `[project]` table.
        Err(UnwalkedManifest::Unknown)
    }
}

/// [`production_roots`] for one package manifest's text: empty for an
/// invalid or virtual manifest, which compiles nothing.
pub(super) fn manifest_production_roots(
    workspace_root: &Path,
    manifest_text: &str,
    package_dir: &Path,
) -> BTreeSet<PathBuf> {
    toml::from_str::<toml::Value>(manifest_text)
        .ok()
        .filter(|manifest| manifest.get("package").is_some())
        .map(|manifest| production_roots(workspace_root, &manifest, package_dir))
        .unwrap_or_default()
}

/// Explicit `[lib]`/`[[bin]]` paths plus the autodiscovered `src/lib.rs`
/// (unless `[lib] path` replaces it), `src/main.rs` and `src/bin/` roots.
fn production_roots(
    workspace_root: &Path,
    manifest: &toml::Value,
    package_dir: &Path,
) -> BTreeSet<PathBuf> {
    production_roots_with_legacy(workspace_root, manifest, package_dir, |_, _| {})
}

/// A declared library replaces the inferred one. Its path defaults to
/// src/lib.rs even with autolib disabled (#15877). A disabled binary
/// sharing this file cannot disable the implicit library (#23710).
fn uses_default_library_path(manifest: &toml::Value) -> bool {
    match manifest.get("lib") {
        Some(lib) => lib
            .get("path")
            .and_then(toml::Value::as_str)
            .is_none_or(|path| path.trim().is_empty()),
        None => {
            manifest
                .get("package")
                .and_then(|package| package.get("autolib"))
                .and_then(toml::Value::as_bool)
                != Some(false)
        }
    }
}

/// An edition-2015 binary can resolve to a path whose stem is not its
/// target name. Keep that name for callers that need the target's flags.
fn production_roots_with_legacy(
    workspace_root: &Path,
    manifest: &toml::Value,
    package_dir: &Path,
    mut legacy_root: impl FnMut(&Path, &str),
) -> BTreeSet<PathBuf> {
    let mut roots = BTreeSet::new();
    collect_explicit_paths(manifest.get("bin"), package_dir, &mut roots);
    if let Some(lib) = manifest.get("lib") {
        collect_explicit_paths(
            Some(&toml::Value::Array(vec![lib.clone()])),
            package_dir,
            &mut roots,
        );
    }
    let src = package_dir.join("src");
    let package = manifest.get("package");
    if uses_default_library_path(manifest) {
        roots.insert(src.join("lib.rs"));
    }
    if discovers_targets(
        manifest,
        || walked_inherited_edition(workspace_root, manifest, package_dir),
        "autobins",
        "bin",
    ) {
        roots.insert(src.join("main.rs"));
        roots.extend(autodiscovered(&src.join("bin")));
    } else {
        // `autobins = false`, or an edition 2015 manifest that declares a
        // `[[bin]]` without setting `autobins`, builds only declared
        // binaries (#15877). A
        // declaration without `path` still resolves to `src/bin/<name>.rs`,
        // `src/bin/<name>/main.rs`, or `src/main.rs` when it carries the
        // package's name, so those stay rooted; an undeclared `src/main.rs`
        // or `src/bin/*` is never compiled and reaches nothing.
        //
        // Both layouts stay rooted even when both exist on disk: existence
        // here is the checkout's, while `--committed` walks HEAD, where a
        // staged alternate layout is absent (#15892 review). An absent root
        // reaches nothing, so the extra candidate can only keep a file
        // reached, never drop a built one.
        roots.extend(named_default_candidates(
            manifest.get("bin"),
            &src.join("bin"),
        ));
        let package_name = package
            .and_then(|package| package.get("name"))
            .and_then(toml::Value::as_str);
        let names_package_bin = manifest
            .get("bin")
            .and_then(toml::Value::as_array)
            .is_some_and(|bins| {
                bins.iter().any(|bin| {
                    bin.get("path").is_none()
                        && bin.get("name").and_then(toml::Value::as_str) == package_name
                        && package_name.is_some()
                })
            });
        if names_package_bin {
            roots.insert(src.join("main.rs"));
        }
        // Edition 2015 resolves a path-less `[[bin]]` that matches no
        // inferred layout (`src/bin/<name>.rs`, `src/bin/<name>/main.rs`,
        // `src/main.rs` for the package's name) through Cargo's legacy
        // fallback: the first of `src/<name>.rs`, `src/main.rs` and
        // `src/bin/main.rs` that exists. An inherited or absent edition may
        // be 2015, so the fallback stays modeled there too (#15892 review).
        // Presence is read through the committed-source view the walk
        // reads; an unreadable candidate counts as present, so it can only
        // keep a root, never drop a built one (#16051 review).
        let edition = package.and_then(|package| package.get("edition"));
        let modern_edition = edition
            .and_then(toml::Value::as_str)
            .is_some_and(|edition| edition != "2015");
        if !modern_edition {
            let legacy_names = manifest
                .get("bin")
                .and_then(toml::Value::as_array)
                .into_iter()
                .flatten()
                .filter(|bin| bin.get("path").is_none())
                .filter_map(|bin| bin.get("name").and_then(toml::Value::as_str))
                .map(str::trim)
                .filter(|name| !name.is_empty());
            for name in legacy_names {
                let mut inferred = vec![
                    src.join("bin").join(format!("{name}.rs")),
                    src.join("bin").join(name).join("main.rs"),
                ];
                if Some(name) == package_name {
                    inferred.push(src.join("main.rs"));
                }
                if inferred
                    .iter()
                    .any(|candidate| root_present(workspace_root, candidate) != Some(false))
                {
                    continue;
                }
                for candidate in [
                    src.join(format!("{name}.rs")),
                    src.join("main.rs"),
                    src.join("bin").join("main.rs"),
                ] {
                    let present = root_present(workspace_root, &candidate) == Some(true);
                    if present {
                        legacy_root(&candidate, name);
                    }
                    roots.insert(candidate);
                    if present {
                        break;
                    }
                }
            }
        }
    }
    roots
        .into_iter()
        .map(|root| lexical(&normalize(&root)))
        .collect()
}

/// Whether the manifest itself leaves the package without a library or
/// binary target (#15892 review): `autobins = false` with no `[[bin]]`, no
/// `[lib]` table, and no discoverable `src/lib.rs`. Cargo then builds only
/// test, bench and example targets, so a completed walk of those judges
/// every file even though no production root was read. A package whose
/// manifest names a production target it cannot read stays unjudged.
fn manifest_rules_out_production(
    workspace_root: &Path,
    manifest: &toml::Value,
    package_dir: &Path,
) -> bool {
    let package = manifest.get("package");
    let disabled = |key: &str| {
        package
            .and_then(|package| package.get(key))
            .and_then(toml::Value::as_bool)
            == Some(false)
    };
    disabled("autobins")
        && manifest.get("bin").is_none()
        && manifest.get("lib").is_none()
        && (disabled("autolib")
            // Read through the same committed-source view as the walk; an
            // unreadable `src/lib.rs` is not an absent one.
            || matches!(
                read_source(workspace_root, &package_dir.join("src").join("lib.rs")),
                SourceRead::Absent
            ))
}

/// Whether Cargo autodiscovers targets of one kind (`autobins`/`bin`,
/// `autotests`/`test`, `autobenches`/`bench`, `autoexamples`/`example`).
/// An explicit `auto* = true|false` decides. Unset, edition 2015 turns
/// discovery off as soon as the manifest declares any target of that kind
/// (#15877); a manifest without `edition` is edition 2015. An inherited
/// `edition.workspace = true` asks `inherited_edition`, which resolves it
/// with [`inherited_workspace_edition`] (#17260). An edition that stays
/// unresolved keeps discovery on, so an unknown edition never drops a root.
pub(crate) fn discovers_targets(
    manifest: &toml::Value,
    inherited_edition: impl FnOnce() -> Option<u32>,
    auto_key: &str,
    section: &str,
) -> bool {
    let package = manifest.get("package");
    if let Some(explicit) = package
        .and_then(|package| package.get(auto_key))
        .and_then(toml::Value::as_bool)
    {
        return explicit;
    }
    let declares_kind = manifest
        .get(section)
        .and_then(toml::Value::as_array)
        .is_some_and(|targets| !targets.is_empty());
    if !declares_kind {
        return true;
    }
    let edition_2015 = match package.and_then(|package| package.get("edition")) {
        None => true,
        Some(toml::Value::Table(spec))
            if spec.get("workspace").and_then(toml::Value::as_bool) == Some(true) =>
        {
            inherited_edition() == Some(2015)
        }
        Some(edition) => edition.as_str() == Some("2015"),
    };
    !edition_2015
}

/// The edition year a package with `edition.workspace = true` inherits:
/// the `[workspace.package] edition` of the one workspace Cargo reads for
/// it, which is the explicit `package.workspace` pointer, else the first
/// ancestor of `manifest_dir` (its own directory included) whose manifest
/// has a `[workspace]` table. `manifest_dir` is relative to the analysis
/// root and `read` parses the manifest in a root-relative directory, so the
/// lookup never leaves the root; an absolute directory, a pointer that
/// escapes the root, or a workspace without that key is `None` (#17260).
pub(crate) fn inherited_workspace_edition(
    manifest_dir: &Path,
    package: &toml::Table,
    read: impl Fn(&Path) -> Option<toml::Table>,
) -> Option<u32> {
    if manifest_dir.has_root() {
        return None;
    }
    let workspace_dir: PathBuf = match package.get("workspace") {
        Some(pointer) => {
            let pointed = manifest_dir.join(pointer.as_str()?);
            let pointed = pointed.strip_prefix(".").unwrap_or(&pointed);
            PathBuf::from(normalize_components(pointed)?)
        }
        None => manifest_dir
            .ancestors()
            .find(|dir| read(dir).is_some_and(|parsed| parsed.contains_key("workspace")))?
            .to_path_buf(),
    };
    read(&workspace_dir)?
        .get("workspace")?
        .as_table()?
        .get("package")?
        .as_table()?
        .get("edition")?
        .as_str()?
        .trim()
        .parse()
        .ok()
}

/// `/`-joined components of a relative path with `.` and in-package `..`
/// resolved lexically; `None` for a `..` that escapes, roots or prefixes.
pub(crate) fn normalize_components(path: &Path) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(part) => parts.push(part.to_str()?.to_string()),
            std::path::Component::CurDir => {}
            // Lexical `..` stays inside the package or the path is unusable.
            std::path::Component::ParentDir => {
                parts.pop()?;
            }
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

/// The `[workspace.package] edition` for a package walked through the
/// committed-source view, read through that same view.
fn walked_inherited_edition(
    workspace_root: &Path,
    manifest: &toml::Value,
    package_dir: &Path,
) -> Option<u32> {
    let package = manifest.get("package")?.as_table()?;
    inherited_workspace_edition(package_dir, package, |dir| {
        match read_source(workspace_root, &dir.join("Cargo.toml")) {
            SourceRead::Text(text) => text.parse::<toml::Table>().ok(),
            _ => None,
        }
    })
}

/// Test, bench, example and build-script roots, declared and autodiscovered.
fn evidence_roots(
    workspace_root: &Path,
    manifest: &toml::Value,
    manifest_text: &str,
    package_dir: &Path,
) -> BTreeSet<PathBuf> {
    let declared = declared_targets_from_manifest(manifest_text, package_dir);
    let mut roots = BTreeSet::new();
    roots.extend(declared.tests);
    roots.extend(declared.benches);
    roots.extend(declared.build_script);
    collect_explicit_paths(manifest.get("example"), package_dir, &mut roots);
    // `autotests = false` (and its bench and example twins), or edition 2015
    // with a declared target of that kind, turns Cargo's discovery off:
    // only declared targets build, and a declaration without `path` still
    // defaults to `<dir>/<name>.rs` or `<dir>/<name>/main.rs` (#6965, #15877).
    for (dir, auto_key, section) in [
        ("tests", "autotests", "test"),
        ("benches", "autobenches", "bench"),
        ("examples", "autoexamples", "example"),
    ] {
        let dir = package_dir.join(dir);
        if discovers_targets(
            manifest,
            || walked_inherited_edition(workspace_root, manifest, package_dir),
            auto_key,
            section,
        ) {
            roots.extend(autodiscovered(&dir).into_iter().filter(|root| {
                section != "test" || !autodiscovered_test_is_shadowed(manifest, package_dir, root)
            }));
        } else {
            roots.extend(named_default_roots(
                workspace_root,
                manifest.get(section),
                &dir,
            ));
        }
    }
    roots
        .into_iter()
        .map(|root| lexical(&normalize(&root)))
        .collect()
}

/// The package directory of a file that sits where Cargo autodiscovers an
/// integration-test root: `<package>/tests/<name>.rs` or
/// `<package>/tests/<name>/main.rs`.
fn autodiscovered_test_root_package_dir(file: &Path) -> Option<&Path> {
    let parent = file.parent()?;
    let is_tests = |dir: &Path| dir.file_name().and_then(|name| name.to_str()) == Some("tests");
    if is_tests(parent) {
        parent.parent()
    } else if file.file_name().and_then(|name| name.to_str()) == Some("main.rs")
        && parent.parent().is_some_and(is_tests)
    {
        parent.parent().and_then(Path::parent)
    } else {
        None
    }
}

/// For each shadowed integration-test root among the root-relative `files`
/// whose module tree resolves completely ([`shadowed_test_root_trees`]): the
/// `files` that are the root or sit in its tree, in the spelling they were
/// given in.
pub(crate) fn loaded_files_in_shadowed_test_root_trees<'a>(
    workspace_root: &Path,
    files: impl Iterator<Item = &'a Path>,
) -> Vec<BTreeSet<&'a Path>> {
    let anchored = files
        .map(|file| (lexical(&normalize(&workspace_root.join(file))), file))
        .collect::<Vec<_>>();
    shadowed_test_root_trees(workspace_root, anchored.iter().map(|(path, _)| &**path))
        .into_iter()
        .map(|tree| {
            anchored
                .iter()
                .filter(|(path, _)| tree.contains(path))
                .map(|(_, file)| *file)
                .collect()
        })
        .collect()
}

/// Whether an integration-test root is one libtest does not run for the
/// #19999 tree rule: it is shadowed ([`autodiscovered_test_is_shadowed`]),
/// it declares `#![no_main]`, or — for a `tests/<name>/main.rs` root only —
/// a `[[test]]` table of any name places a switched-off or harness-less
/// target on the file (`harness = false`, `test = false`, or a
/// `required-features` set the package defaults do not meet) with no
/// running table on the same file, or discovery is off (`autotests =
/// false` or the edition-2015 rule) with no running declared target on it.
/// The switched-off and discovery-off readings stay on the `main.rs` form:
/// the flat `tests/<name>.rs` form already has its own crediting check
/// (#19189/#19212), and dropping a `#[path]`-loaded file of a flat
/// `harness = false` root would move it below the class main gives it
/// (#19210). A running declared target on the file, or a discovered root
/// with no such declaration, answers no.
fn test_root_not_run(
    workspace_root: &Path,
    manifest: &toml::Value,
    package_dir: &Path,
    file: &Path,
) -> bool {
    if root_declares_no_main(workspace_root, file) {
        return true;
    }
    if autodiscovered_test_is_shadowed(manifest, package_dir, file) {
        return true;
    }
    if !is_main_rs_test_root(package_dir, file) {
        return false;
    }
    let mut has_switched = false;
    let mut has_running = false;
    if let Some(entries) = manifest.get("test").and_then(toml::Value::as_array) {
        let defaults = default_enabled_features(workspace_root, manifest);
        for entry in entries {
            if !declared_test_entry_points_at_file(entry, package_dir, file) {
                continue;
            }
            if declared_test_entry_runs(&defaults, entry) {
                has_running = true;
            } else {
                has_switched = true;
            }
        }
    }
    if has_running {
        return false;
    }
    if has_switched {
        return true;
    }
    !discovers_targets(
        manifest,
        || walked_inherited_edition(workspace_root, manifest, package_dir),
        "autotests",
        "test",
    )
}

/// Whether `file` is a `tests/<name>/main.rs` root of the package.
fn is_main_rs_test_root(package_dir: &Path, file: &Path) -> bool {
    let file = lexical(&normalize(file));
    let tests_dir = lexical(&normalize(&package_dir.join("tests")));
    file.file_name().and_then(|name| name.to_str()) == Some("main.rs")
        && file.parent().and_then(Path::parent) == Some(tests_dir.as_path())
}

/// Whether a `[[test]]` entry places its target on `file`: by an explicit
/// `path`, or by a name-only entry whose name is the root's target name when
/// the twin layout (`<name>.rs` versus `<name>/main.rs`) is absent, since
/// Cargo drops a name-only entry when both layouts exist.
fn declared_test_entry_points_at_file(
    entry: &toml::Value,
    package_dir: &Path,
    file: &Path,
) -> bool {
    let file = lexical(&normalize(file));
    let paths = declared_test_entry_paths(entry, package_dir);
    paths.contains(&file)
        && paths
            .iter()
            .all(|other| other == &file || !is_file_at(other))
}

/// An explicit path, or the two possible layouts of a pathless test. The
/// caller still checks that a second layout does not exist.
fn declared_test_entry_paths(entry: &toml::Value, package_dir: &Path) -> Vec<PathBuf> {
    if let Some(path) = entry.get("path").and_then(toml::Value::as_str) {
        let path = path.trim();
        if path.is_empty() {
            return Vec::new();
        }
        return vec![lexical(&normalize(&package_dir.join(path)))];
    }
    let Some(name) = entry
        .get("name")
        .and_then(toml::Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
    else {
        return Vec::new();
    };
    let dir = package_dir.join("tests");
    vec![
        lexical(&normalize(&dir.join(format!("{name}.rs")))),
        lexical(&normalize(&dir.join(name).join("main.rs"))),
    ]
}

/// Whether a declared `[[test]]` entry runs through libtest under the
/// package defaults: neither `harness` nor `test` is `false`, and every
/// `required-features` entry is enabled by the default feature set.
fn declared_test_entry_runs(defaults: &BTreeSet<String>, entry: &toml::Value) -> bool {
    target_runs_libtest(entry) && required_features_met(defaults, entry)
}

fn target_runs_libtest(entry: &toml::Value) -> bool {
    entry.get("harness").and_then(toml::Value::as_bool) != Some(false)
        && entry.get("test").and_then(toml::Value::as_bool) != Some(false)
}

fn required_features_met(enabled: &BTreeSet<String>, entry: &toml::Value) -> bool {
    let Some(required) = entry.get("required-features") else {
        return true;
    };
    let Some(required) = required.as_array() else {
        return true;
    };
    required
        .iter()
        .all(|feature| feature.as_str().is_some_and(|name| enabled.contains(name)))
}

/// The package's own features enabled by `default`, expanded through
/// feature definitions. A strong request on an optional dependency
/// also activates its local key, including a rename (#23710).
fn default_enabled_features(root: &Path, manifest: &toml::Value) -> BTreeSet<String> {
    let mut enabled = BTreeSet::new();
    let Some(features) = manifest.get("features").and_then(toml::Value::as_table) else {
        return enabled;
    };
    // The declared feature named default is enabled even when its list of
    // implied features is empty. Cargo accepts it in required-features.
    let mut queue = Vec::new();
    if features.contains_key("default") {
        queue.push("default".to_owned());
    }
    while let Some(name) = queue.pop() {
        let name = if let Some((dep, _)) = name.split_once('/') {
            if dep.ends_with('?') || !active_optional_dependency(root, manifest, dep) {
                continue;
            }
            dep.to_owned()
        } else {
            name
        };
        if name.starts_with("dep:") || !enabled.insert(name.clone()) {
            continue;
        }
        if let Some(entries) = features.get(&name).and_then(toml::Value::as_array) {
            queue.extend(
                entries
                    .iter()
                    .filter_map(|entry| entry.as_str().map(str::to_string)),
            );
        }
    }
    enabled
}

/// Use the analyzed manifest. A strong dependency request enables its
/// local key only through a dependency table that Cargo actually selects.
/// Target predicates use rustc's cfgs, without package features or `test`.
fn active_optional_dependency(root: &Path, manifest: &toml::Value, dep: &str) -> bool {
    let optional = |scope: &toml::Value| {
        [
            scope.get("dependencies"),
            scope
                .get("build-dependencies")
                .or_else(|| scope.get("build_dependencies")),
        ]
        .into_iter()
        .flatten()
        .any(|deps| {
            deps.get(dep)
                .and_then(|spec| spec.get("optional"))
                .and_then(toml::Value::as_bool)
                == Some(true)
        })
    };
    if optional(manifest) {
        return true;
    }
    let Some(targets) = manifest.get("target").and_then(toml::Value::as_table) else {
        return false;
    };
    let native = !super::cargo_configuration_may_select_a_target(root);
    let empty = BTreeSet::new();
    targets.iter().any(|(key, scope)| {
        if !optional(scope) {
            return false;
        }
        if native {
            manifest_target_key_active_for_plain_host_test(key, &empty, true)
        } else {
            // A configured build may use another platform. Only a predicate
            // independent of all platform facts, e.g. `cfg(all())`, can grant it.
            cfg_attribute_decided_with_atoms_off(&format!("#[{key}]"), &empty) == Some(true)
        }
    })
}

/// Whether the root file's inner attributes declare `#![no_main]`, so no
/// libtest main is generated for it. Only the inner attributes at the head
/// of the file count; comments before them are skipped, and any other head
/// shape answers no.
fn root_declares_no_main(workspace_root: &Path, file: &Path) -> bool {
    let SourceRead::Text(source) = read_source(workspace_root, file) else {
        return false;
    };
    let mut rest = source.as_str();
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("//") {
            rest = after.split_once('\n').map_or("", |(_, tail)| tail);
            continue;
        }
        if let Some(after) = rest.strip_prefix("/*") {
            let mut depth = 1usize;
            let mut tail = after;
            loop {
                match (tail.find("/*"), tail.find("*/")) {
                    (Some(open), Some(close)) if open < close => {
                        depth += 1;
                        tail = &tail[open + 2..];
                    }
                    (_, Some(close)) => {
                        depth -= 1;
                        tail = &tail[close + 2..];
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => return false,
                }
            }
            rest = tail;
            continue;
        }
        let Some(after) = rest.strip_prefix("#!") else {
            return false;
        };
        let after = after.trim_start();
        let Some(after) = after.strip_prefix('[') else {
            return false;
        };
        let Some(close) = after.find(']') else {
            return false;
        };
        let body: String = after[..close]
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        if body == "no_main" {
            return true;
        }
        rest = &after[close + 1..];
    }
}

/// One entry per shadowed integration-test root among `files`
/// ([`autodiscovered_test_is_shadowed`]): the root with the files its module
/// tree loads through `mod`, `#[path]` and `include!` edges. Cargo builds
/// none of these as part of that root, so whether one is compiled depends
/// only on what else reaches it. A root whose tree does not resolve
/// completely (a `cfg_attr` or otherwise unresolved `#[path]`, a macro that
/// may declare modules, a non-literal `include!`, an unreadable file) has no
/// entry: the tree may load a file the walk cannot name, so nothing is
/// concluded from it. `files` are anchored at the workspace root, as the
/// walks spell them, and come back lexically normalised. A missing or
/// unparsed manifest shadows nothing.
fn shadowed_test_root_trees<'a>(
    workspace_root: &Path,
    files: impl Iterator<Item = &'a Path>,
) -> Vec<BTreeSet<PathBuf>> {
    let mut manifests: BTreeMap<PathBuf, Option<toml::Value>> = BTreeMap::new();
    let roots = files
        .filter(|file| {
            let Some(package_dir) = autodiscovered_test_root_package_dir(file) else {
                return false;
            };
            manifests
                .entry(package_dir.to_path_buf())
                .or_insert_with(|| {
                    read_manifest(workspace_root, package_dir)
                        .ok()
                        .map(|(_, manifest)| manifest)
                })
                .as_ref()
                .is_some_and(|manifest| {
                    test_root_not_run(workspace_root, manifest, package_dir, file)
                })
        })
        .map(|file| lexical(&normalize(file)))
        .collect::<BTreeSet<_>>();
    // No file has this name, so the search runs until the walk is exhausted.
    let exhaust = [PathBuf::from("\0")];
    let lexical_root = lexical(&normalize(workspace_root));
    let canonical_root = std::fs::canonicalize(workspace_root).ok();
    roots
        .into_iter()
        .filter_map(|root| {
            let mut walk =
                PackageWalk::from_loaded_files(vec![(root.clone(), ChildAnchor::Directory)]);
            walk.workspace_only = true;
            walk.find(workspace_root, &exhaust);
            if !walk.complete || !walk.unresolved_paths.is_empty() {
                return None;
            }
            // The files as the walk spelled them. `reached` also holds the
            // canonical spelling of each, which is another path whenever the
            // root is relative or a symlink sits on the way. A file that a
            // symlink below the root reaches has a second name the tree
            // would not hold, so such a tree is not judged.
            let mut tree = BTreeSet::from([root.clone()]);
            for (file, scan) in &walk.scans {
                if scan.is_none() {
                    continue;
                }
                let relative = file.strip_prefix(&lexical_root).ok()?;
                if let (Ok(canonical), Some(canonical_root)) =
                    (std::fs::canonicalize(file), canonical_root.as_ref())
                    && canonical != canonical_root.join(relative)
                {
                    return None;
                }
                tree.insert(file.clone());
            }
            // A file that is a target root of its own (a bench, an example,
            // another test, a build script) has a reading as that target,
            // which the unbuilt root's `mod` item only overlays. The root
            // itself is one when another explicit target names its path:
            // Cargo then builds it under that name.
            if tree
                .iter()
                .any(|file| file != &root && is_target_root(workspace_root, file))
            {
                return None;
            }
            Some(tree)
        })
        .collect()
}

/// The files of one shadowed tree ([`loaded_files_in_shadowed_test_root_trees`],
/// root-relative) that an integration-test target `cargo test` runs loads
/// through resolved `mod`, `#[path]` and `include!` edges, in the spelling
/// they were given in. Only the test targets of the shadowed root's own
/// package are asked ([`running_test_roots`]): that manifest is the one that
/// leaves the root unbuilt, so its targets are the ones the root's absence
/// is weighed against. A positive answer, never a proof of absence.
pub(crate) fn shadowed_tree_files_running_tests_load<'a>(
    workspace_root: &Path,
    tree: &BTreeSet<&'a Path>,
) -> BTreeSet<&'a Path> {
    let anchored = tree
        .iter()
        .map(|file| (lexical(&normalize(&workspace_root.join(file))), *file))
        .collect::<Vec<_>>();
    let mut walks = anchored
        .iter()
        .filter_map(|(file, _)| {
            let package_dir = autodiscovered_test_root_package_dir(file)?;
            let (manifest_text, manifest) = read_manifest(workspace_root, package_dir).ok()?;
            test_root_not_run(workspace_root, &manifest, package_dir, file).then(|| {
                let mut seeds: Vec<(PathBuf, ChildAnchor)> =
                    running_test_roots(workspace_root, &manifest, &manifest_text, package_dir)
                        .into_iter()
                        // The root this tree belongs to can itself sit among
                        // the evidence roots (a `#![no_main]` or undiscovered
                        // root still does); it runs no tests, so it is no seed.
                        .filter(|root| {
                            !test_root_not_run(workspace_root, &manifest, package_dir, root)
                        })
                        .map(|root| (root, ChildAnchor::Directory))
                        .collect();
                // `cargo test` also runs the unit tests a library or binary
                // root's module tree compiles, so a file such a root loads
                // keeps its reading too.
                seeds.extend(
                    production_roots(workspace_root, &manifest, package_dir)
                        .into_iter()
                        .map(|root| (root, ChildAnchor::Directory)),
                );
                let mut walk = PackageWalk::from_loaded_files(seeds);
                // This walk is made only because a shadowed root exists, so
                // it reads nothing a run without that root would not read:
                // a file above the workspace stays unread, and what lies
                // behind it is not found.
                walk.workspace_only = true;
                walk
            })
        })
        .collect::<Vec<_>>();
    anchored
        .into_iter()
        .filter(|(file, _)| {
            let target = [file.clone()];
            walks
                .iter_mut()
                .any(|walk| walk.find(workspace_root, &target).is_some())
        })
        .map(|(_, file)| file)
        .collect()
}

/// The integration-test roots of one package that `cargo test` builds and
/// runs with libtest: the declared and discovered `[[test]]` roots
/// [`evidence_roots`] reads, without the bench, example and build-script
/// roots. A package with any `[[test]]` entry that spells `test`, `harness`
/// or `required-features` names none, so a target those keys may switch off
/// is never taken for a running one.
fn running_test_roots(
    workspace_root: &Path,
    manifest: &toml::Value,
    manifest_text: &str,
    package_dir: &Path,
) -> BTreeSet<PathBuf> {
    let switched = match manifest.get("test") {
        None => false,
        Some(toml::Value::Array(entries)) => entries.iter().any(|entry| {
            ["test", "harness", "required-features"]
                .iter()
                .any(|key| entry.get(key).is_some())
        }),
        Some(_) => true,
    };
    if switched {
        return BTreeSet::new();
    }
    integration_test_roots(workspace_root, manifest, manifest_text, package_dir)
}

/// All candidate integration-test roots. A caller granting evidence must
/// still check whether the particular target runs.
fn integration_test_roots(
    workspace_root: &Path,
    manifest: &toml::Value,
    manifest_text: &str,
    package_dir: &Path,
) -> BTreeSet<PathBuf> {
    // An inherited edition decides whether discovery is on, and its lookup
    // reads root-relative directories only. One that cannot be read names
    // no running target, rather than passing for a current edition.
    let inherits_edition = manifest
        .get("package")
        .and_then(|package| package.get("edition"))
        .is_some_and(|edition| !edition.is_str());
    let anchored_root = lexical(&normalize(workspace_root));
    let inherited_edition = manifest
        .get("package")
        .and_then(toml::Value::as_table)
        .zip(package_dir.strip_prefix(&anchored_root).ok())
        .and_then(|(package, relative)| {
            inherited_workspace_edition(relative, package, |dir| {
                match read_source(workspace_root, &anchored_root.join(dir).join("Cargo.toml")) {
                    SourceRead::Text(text) => text.parse::<toml::Table>().ok(),
                    _ => None,
                }
            })
        });
    if inherits_edition && inherited_edition.is_none() {
        return BTreeSet::new();
    }
    let mut roots = BTreeSet::new();
    roots.extend(declared_targets_from_manifest(manifest_text, package_dir).tests);
    let dir = package_dir.join("tests");
    if discovers_targets(manifest, || inherited_edition, "autotests", "test") {
        roots.extend(
            autodiscovered(&dir)
                .into_iter()
                .filter(|root| !autodiscovered_test_is_shadowed(manifest, package_dir, root)),
        );
    } else {
        roots.extend(named_default_roots(
            workspace_root,
            manifest.get("test"),
            &dir,
        ));
    }
    roots
        .into_iter()
        .map(|root| lexical(&normalize(&root)))
        .collect()
}

/// Whether a manifest above `file` makes it a crate root: a production or
/// evidence root of the package walk, or the build script. A manifest that
/// cannot be read as a package counts as one that does, so nothing is
/// concluded from it.
fn is_target_root(workspace_root: &Path, file: &Path) -> bool {
    ancestor_manifest_dirs(workspace_root, file)
        .into_iter()
        .any(|package_dir| {
            let (manifest_text, manifest) = match read_manifest(workspace_root, &package_dir) {
                Ok(read) => read,
                // A virtual workspace manifest declares no target.
                Err(UnwalkedManifest::VirtualWorkspace) => return false,
                Err(UnwalkedManifest::Unknown) => return true,
            };
            let build = manifest
                .get("package")
                .and_then(|package| package.get("build"))
                .and_then(toml::Value::as_str)
                .unwrap_or("build.rs");
            lexical(&normalize(&package_dir.join(build))) == *file
                || production_roots(workspace_root, &manifest, &package_dir)
                    .iter()
                    .any(|root| lexical(&normalize(root)) == *file)
                || evidence_roots(workspace_root, &manifest, &manifest_text, &package_dir)
                    .contains(file)
        })
}

/// Whether an autodiscovered integration-test root (`tests/<name>.rs` or
/// `tests/<name>/main.rs`) is shadowed: Cargo gives each discovered file the
/// target name `<name>` and skips it when an explicit `[[test]]` already has
/// that exact name with a `path` elsewhere, so the file is never built
/// (#19189, measured with cargo 1.100.0). A same-named entry without `path`
/// resolves to the discovered file itself and an entry whose `path` is this
/// file is the target, so neither shadows. Names compare exactly: `my-api`
/// and `my_api` are different targets. `package_dir` and `file` are in the
/// same (root-relative or absolute) spelling.
pub(crate) fn autodiscovered_test_is_shadowed(
    manifest: &toml::Value,
    package_dir: &Path,
    file: &Path,
) -> bool {
    let file = lexical(&normalize(file));
    let tests_dir = lexical(&normalize(&package_dir.join("tests")));
    inferred_target_name(&tests_dir, &file)
        .is_some_and(|name| target_path_overridden(manifest.get("test"), package_dir, &file, name))
}

fn inferred_target_name<'a>(dir: &Path, file: &'a Path) -> Option<&'a str> {
    if file.parent() == Some(dir) {
        file.file_stem().and_then(|stem| stem.to_str())
    } else if file.ends_with("main.rs") && file.parent().and_then(Path::parent) == Some(dir) {
        file.parent()?.file_name()?.to_str()
    } else {
        None
    }
}

fn target_path_overridden(
    entries: Option<&toml::Value>,
    package_dir: &Path,
    file: &Path,
    name: &str,
) -> bool {
    entries
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .any(|entry| {
            entry.get("name").and_then(toml::Value::as_str) == Some(name)
                && entry
                    .get("path")
                    .and_then(toml::Value::as_str)
                    .map(str::trim)
                    .filter(|path| !path.is_empty())
                    .is_some_and(|path| lexical(&normalize(&package_dir.join(path))) != file)
        })
}

/// The default paths of declared targets that name no `path`:
/// `<dir>/<name>.rs` and `<dir>/<name>/main.rs`. When both layouts exist
/// on disk Cargo refuses the manifest ("multiple target files found",
/// #6979 item 4); for test, bench and example roots this collector models
/// that as neither path being rooted, which only withholds evidence.
/// Both default layouts, `<dir>/<name>.rs` and `<dir>/<name>/main.rs`, of
/// every declared target that names no `path`, whatever exists on disk.
fn named_default_candidates(target_entries: Option<&toml::Value>, dir: &Path) -> Vec<PathBuf> {
    target_entries
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| entry.get("path").is_none())
        .filter_map(|entry| entry.get("name").and_then(toml::Value::as_str))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .flat_map(|name| {
            [
                dir.join(format!("{name}.rs")),
                dir.join(name).join("main.rs"),
            ]
        })
        .collect()
}

fn named_default_roots(
    workspace_root: &Path,
    target_entries: Option<&toml::Value>,
    dir: &Path,
) -> Vec<PathBuf> {
    let Some(entries) = target_entries.and_then(toml::Value::as_array) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter(|entry| entry.get("path").is_none())
        .filter_map(|entry| entry.get("name").and_then(toml::Value::as_str))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .flat_map(|name| {
            let file = dir.join(format!("{name}.rs"));
            let directory = dir.join(name).join("main.rs");
            // Presence through the committed-source view, so a staged
            // alternate layout cannot drop a committed target (#16051
            // review). An unreadable layout is not proof of absence.
            let file_present = root_present(workspace_root, &file);
            let directory_present = root_present(workspace_root, &directory);
            if file_present == Some(true) && directory_present == Some(true) {
                return Vec::new();
            }
            let mut roots = Vec::new();
            if !(file_present == Some(false) && directory_present == Some(true)) {
                roots.push(file);
            }
            if !(directory_present == Some(false) && file_present == Some(true)) {
                roots.push(directory);
            }
            roots
        })
        .collect()
}

/// Whether a candidate target root exists at `HEAD` for name-only layout walks.
fn root_present(workspace_root: &Path, file: &Path) -> Option<bool> {
    crate::analysis::committed_source::head_regular_file_present(workspace_root, file)
}

/// Cargo's autodiscovery shapes under one directory: `<dir>/<name>.rs` and
/// `<dir>/<name>/main.rs`.
fn autodiscovered(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = read_dir_at(dir) else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if is_dir_at(&path) {
            roots.push(path.join("main.rs"));
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            roots.push(path);
        }
    }
    roots
}

impl PackageWalk {
    /// A walk over the package in `package_dir`, or its non-package classification.
    fn new(workspace_root: &Path, package_dir: &Path) -> Result<Self, UnwalkedManifest> {
        let (manifest_text, manifest) = read_manifest(workspace_root, package_dir)?;
        let production_roots = production_roots(workspace_root, &manifest, package_dir);
        let evidence_roots = evidence_roots(workspace_root, &manifest, &manifest_text, package_dir);
        let production_root_read =
            manifest_rules_out_production(workspace_root, &manifest, package_dir);
        let package_dir = lexical(&normalize(package_dir));
        Ok(Self {
            queue: production_roots
                .iter()
                .map(|root| (root.clone(), ChildAnchor::Directory))
                .collect(),
            other_phase_roots: Some((
                Origin::Evidence,
                evidence_roots
                    .into_iter()
                    .map(|root| (root, ChildAnchor::Directory))
                    .collect(),
            )),
            phase: Origin::Production,
            package_dir: Some(package_dir),
            seen_load_edge: false,
            visited: BTreeSet::new(),
            reached: BTreeMap::new(),
            production_roots,
            production_root_read,
            scans: BTreeMap::new(),
            read_ahead: BTreeMap::new(),
            pending_read_ahead_limit: MAX_PENDING_READ_AHEAD,
            complete: true,
            unresolved_paths: Vec::new(),
            follow_unresolved_paths: false,
            workspace_only: false,
            route_tags: BTreeMap::new(),
            reached_tags: BTreeMap::new(),
            route_walk: None,
        })
    }

    /// A walk from files loaded through `#[path]` or `include!`, outside any
    /// one package's target roots.
    fn from_loaded_files(files: Vec<(PathBuf, ChildAnchor)>) -> Self {
        Self {
            queue: files,
            other_phase_roots: None,
            phase: Origin::Production,
            package_dir: None,
            seen_load_edge: false,
            visited: BTreeSet::new(),
            reached: BTreeMap::new(),
            production_roots: BTreeSet::new(),
            production_root_read: false,
            scans: BTreeMap::new(),
            read_ahead: BTreeMap::new(),
            pending_read_ahead_limit: MAX_PENDING_READ_AHEAD,
            complete: true,
            unresolved_paths: Vec::new(),
            follow_unresolved_paths: false,
            workspace_only: false,
            route_tags: BTreeMap::new(),
            reached_tags: BTreeMap::new(),
            route_walk: None,
        }
    }

    /// Whether any `mod` with an unresolved `#[path]` this exhausted walk met
    /// spells a route to `targets`: one of its literal targets, or a file
    /// below one through further module edges. Returns the first such
    /// declaration's file and line.
    fn unresolved_route_to(
        &mut self,
        workspace_root: &Path,
        targets: &[PathBuf],
    ) -> Option<(PathBuf, usize)> {
        if self.unresolved_paths.is_empty() {
            return None;
        }
        let declarations = &self.unresolved_paths;
        let route = self.route_walk.get_or_insert_with(|| {
            let mut entries = Vec::new();
            let mut route_tags = BTreeMap::new();
            for (tag, declaration) in declarations.iter().enumerate() {
                for entry in &declaration.targets {
                    route_tags.entry(entry.clone()).or_insert(tag);
                    entries.push(entry.clone());
                }
            }
            let mut route = Self::from_loaded_files(entries);
            route.follow_unresolved_paths = true;
            route.workspace_only = self.workspace_only;
            route.route_tags = route_tags;
            Box::new(route)
        });
        route.find(workspace_root, targets)?;
        let tag = targets
            .iter()
            .find_map(|target| route.reached_tags.get(target))?;
        self.unresolved_paths
            .get(*tag)
            .map(|declaration| (declaration.declaring_file.clone(), declaration.line))
    }

    /// Where the walk reaches any spelling of the asked-for file (lexical
    /// first, then canonical), exploring only as far as needed.
    fn find(&mut self, workspace_root: &Path, targets: &[PathBuf]) -> Option<Origin> {
        let direction = targets.first()?.clone();
        let evidence_first = self.begin_evidence_first_if_applicable(&direction);
        let mut confirm_production = false;
        loop {
            if let Some(origin) = targets
                .iter()
                .find_map(|target| self.reached.get(target).copied())
            {
                match origin {
                    Origin::Production => return Some(origin),
                    Origin::Evidence
                        if evidence_first && self.seen_load_edge && !confirm_production =>
                    {
                        confirm_production = self.start_deferred_production();
                        if !confirm_production {
                            return Some(origin);
                        }
                    }
                    Origin::Evidence if confirm_production && self.phase == Origin::Production => {
                        // Keep expanding production so a load-edge hit can
                        // still upgrade to Production.
                    }
                    Origin::Evidence => return Some(origin),
                }
            }
            if !self.step(workspace_root, &direction) {
                return targets
                    .iter()
                    .find_map(|target| self.reached.get(target).copied());
            }
        }
    }

    /// Whether `target` sits under this package's `tests/`, `benches/`, or
    /// `examples/` directory.
    fn target_is_under_package_evidence_dir(&self, target: &Path) -> bool {
        let Some(package_dir) = &self.package_dir else {
            return false;
        };
        ["tests", "benches", "examples"].iter().any(|dir| {
            let base = lexical(&normalize(&package_dir.join(dir)));
            target.starts_with(&base)
        })
    }

    /// Swap the pending production queue for evidence roots when this is a
    /// fresh walk toward a `tests/` / `benches/` / `examples/` file.
    fn begin_evidence_first_if_applicable(&mut self, target: &Path) -> bool {
        if !self.visited.is_empty() || !self.scans.is_empty() {
            return false;
        }
        if self.phase != Origin::Production {
            return false;
        }
        if self.production_roots.contains(target) {
            return false;
        }
        if !self.target_is_under_package_evidence_dir(target) {
            return false;
        }
        let Some((Origin::Evidence, evidence)) = self.other_phase_roots.take() else {
            return false;
        };
        if evidence.is_empty() {
            self.other_phase_roots = Some((Origin::Evidence, evidence));
            return false;
        }
        let production = std::mem::replace(&mut self.queue, evidence);
        self.other_phase_roots = Some((Origin::Production, production));
        self.phase = Origin::Evidence;
        self.seen_load_edge = false;
        true
    }

    /// Jump from a still-pending evidence queue to the deferred production
    /// roots, keeping leftover evidence for a later file on this walk.
    fn start_deferred_production(&mut self) -> bool {
        let Some((Origin::Production, roots)) = self.other_phase_roots.take() else {
            return false;
        };
        self.phase = Origin::Production;
        self.visited.clear();
        let leftover = std::mem::replace(&mut self.queue, roots);
        if !leftover.is_empty() {
            self.other_phase_roots = Some((Origin::Evidence, leftover));
        }
        true
    }

    /// Reads and scans `file` together with the unscanned queue entries the
    /// walk would expand next, on the rayon workers. Parsing is most of a
    /// walk's cost (about a millisecond a file), and the walk expands one
    /// file at a time.
    fn scan_ahead(&mut self, workspace_root: &Path, target: &Path, file: &Path) {
        // `file` is expanded next; the others wait in `read_ahead`, which
        // stays within its pending limit. A full cache reads `file` alone
        // without visiting the queue.
        let room = self
            .pending_read_ahead_limit
            .saturating_sub(self.read_ahead.len());
        let others = (READ_AHEAD_FILES - 1).min(room);
        let workspace_only = self.workspace_only;
        let unscanned = |queued: &&PathBuf| {
            queued.as_path() != file
                && !self.scans.contains_key(*queued)
                && !self.read_ahead.contains_key(*queued)
                && !(workspace_only && outside_workspace(workspace_root, queued))
        };
        // The same order `step` picks in: nearest the target first, or the
        // stack top past the directed bound. Past the bound the queue can be
        // long, so only the entries the batch takes are visited.
        let pending = if others == 0 {
            Vec::new()
        } else if self.queue.len() <= DIRECTED_QUEUE_LIMIT {
            // Reversed so the stable sort breaks ties the way `step`'s
            // `max_by_key` does: the later queue entry first.
            let mut nearest = self
                .queue
                .iter()
                .rev()
                .map(|(queued, _)| queued)
                .filter(unscanned)
                .collect::<Vec<_>>();
            nearest.sort_by_key(|queued| std::cmp::Reverse(shared_prefix_len(queued, target)));
            nearest
        } else {
            let mut stack_top = Vec::new();
            for queued in self.queue.iter().rev().map(|(queued, _)| queued) {
                if stack_top.len() >= others {
                    break;
                }
                if unscanned(&queued) && !stack_top.contains(&queued) {
                    stack_top.push(queued);
                }
            }
            stack_top
        };
        let mut batch = vec![file.to_path_buf()];
        for queued in pending {
            if batch.len() > others {
                break;
            }
            if !batch.contains(queued) {
                batch.push(queued.clone());
            }
        }
        // Workers do not inherit this thread's committed-source overlay, and
        // a committed-history diff must walk `HEAD` content.
        let overlay = crate::analysis::committed_source::current_overlay();
        let reads = batch
            .par_iter()
            .map(|path| {
                crate::analysis::committed_source::with_overlay(overlay.clone(), || {
                    read_module(workspace_root, path)
                })
            })
            .collect::<Vec<_>>();
        self.read_ahead.extend(batch.into_iter().zip(reads));
    }

    /// Whether a completed walk proves every unreached file unreachable. A
    /// package with no readable library or binary root is not a tree this
    /// walk can judge (a partial checkout, a manifest ahead of its sources),
    /// unless its manifest rules out every library and binary target.
    fn proves_unreached(&self) -> bool {
        self.complete && self.production_root_read
    }

    /// Expands one pending entry, preferring the one nearest `target`.
    /// Returns false once both phases are exhausted.
    fn step(&mut self, workspace_root: &Path, target: &Path) -> bool {
        // The directed pick scans the queue, so past a bound the walk falls
        // back to plain depth-first order and stays linear.
        let position = if self.queue.len() <= DIRECTED_QUEUE_LIMIT {
            self.queue
                .iter()
                .enumerate()
                .max_by_key(|(_, (file, _))| shared_prefix_len(file, target))
                .map(|(position, _)| position)
        } else {
            self.queue.len().checked_sub(1)
        };
        let Some(position) = position else {
            return match self.other_phase_roots.take() {
                Some((phase, roots)) => {
                    self.phase = phase;
                    self.visited.clear();
                    self.queue = roots;
                    true
                }
                None => false,
            };
        };
        let (file, anchor) = self.queue.swap_remove(position);
        if !self.visited.insert((file.clone(), anchor)) {
            return true;
        }
        if !self.scans.contains_key(&file) {
            if self.scans.len() >= MAX_WALK_FILES {
                // Stop exploring: the tree is too large to judge.
                self.complete = false;
                self.queue.clear();
                self.other_phase_roots = None;
                return false;
            }
            let outside = self.workspace_only && outside_workspace(workspace_root, &file);
            if !outside && !self.read_ahead.contains_key(&file) {
                self.scan_ahead(workspace_root, target, &file);
            }
            let read = if outside {
                // Not read, so what the file holds or loads stays unknown.
                ModuleRead::Unreadable
            } else {
                self.read_ahead
                    .remove(&file)
                    .unwrap_or_else(|| read_module(workspace_root, &file))
            };
            let scan = match read {
                ModuleRead::Scanned(scan) => Some(scan),
                ModuleRead::Absent => None,
                ModuleRead::Unreadable => {
                    self.complete = false;
                    None
                }
            };
            self.scans.insert(file.clone(), scan);
        }
        let Some(Some(scan)) = self.scans.get(&file) else {
            return true;
        };
        let edges = scan.edges.clone();
        self.complete &= scan.complete;
        if anchor == ChildAnchor::Included
            && edges
                .iter()
                .any(|edge| matches!(edge, RustModuleTreeEdge::Default { .. }))
        {
            self.complete = false;
        }
        if self.phase == Origin::Production && self.production_roots.contains(&file) {
            self.production_root_read = true;
        }
        let tag = self.route_tags.get(&(file.clone(), anchor)).copied();
        match self.phase {
            Origin::Production => {
                self.reached.insert(file.clone(), Origin::Production);
            }
            Origin::Evidence => {
                self.reached.entry(file.clone()).or_insert(Origin::Evidence);
            }
        }
        if let Some(tag) = tag {
            self.reached_tags.entry(file.clone()).or_insert(tag);
        }
        if let Ok(canonical) = std::fs::canonicalize(&file)
            && canonical != file
        {
            match self.phase {
                Origin::Production => {
                    self.reached.insert(canonical.clone(), Origin::Production);
                }
                Origin::Evidence => {
                    self.reached
                        .entry(canonical.clone())
                        .or_insert(Origin::Evidence);
                }
            }
            if let Some(tag) = tag {
                self.reached_tags.entry(canonical).or_insert(tag);
            }
        }
        let directory = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut pending = Vec::new();
        for edge in edges {
            match edge {
                RustModuleTreeEdge::Default { inline, name } => {
                    for base in child_bases(&file, &directory, anchor) {
                        pending.extend(default_module_files(base, &inline, &name));
                    }
                }
                RustModuleTreeEdge::Path(target) => {
                    self.seen_load_edge = true;
                    pending.push((lexical(&directory.join(target)), ChildAnchor::Directory));
                }
                RustModuleTreeEdge::BlockPath { inline, path } => {
                    self.seen_load_edge = true;
                    // A block inside an inline module of an `include!`d
                    // fragment reaches its target below the including
                    // module's directory, which this walk does not know, so
                    // both bases are followed. Role composition marks the
                    // load as block-level for an unindexed fragment too, so
                    // reaching the target no longer credits its tests
                    // (#19984, #20044).
                    for target in block_path_targets(&file, &directory, anchor, &inline, &path) {
                        pending.push((target, ChildAnchor::Directory));
                    }
                }
                RustModuleTreeEdge::InlinePath { inline, path } => {
                    self.seen_load_edge = true;
                    // An item-level `#[path]` inside an inline module of
                    // an `include!`d fragment resolves against the
                    // including module, which this walk does not place, so
                    // it reaches nothing here (as `BlockPath` above).
                    if anchor == ChildAnchor::Included && !inline.is_empty() {
                        continue;
                    }
                    for target in block_path_targets(&file, &directory, anchor, &inline, &path) {
                        pending.push((target, ChildAnchor::Directory));
                    }
                }
                RustModuleTreeEdge::Include(target) => {
                    self.seen_load_edge = true;
                    pending.push((lexical(&directory.join(target)), ChildAnchor::Included));
                }
                RustModuleTreeEdge::UnresolvedPath {
                    inline,
                    name,
                    line,
                    candidates,
                    default_applies,
                } => {
                    self.seen_load_edge = true;
                    // A `cfg_attr` path that does not apply leaves default
                    // resolution, so the default targets are routes too.
                    let mut targets = candidates
                        .iter()
                        .map(|candidate| {
                            (lexical(&directory.join(candidate)), ChildAnchor::Directory)
                        })
                        .collect::<Vec<_>>();
                    let bases = if default_applies {
                        child_bases(&file, &directory, anchor)
                    } else {
                        Vec::new()
                    };
                    for base in bases {
                        let base = inline.iter().fold(base, |base, segment| base.join(segment));
                        targets.push((base.join(format!("{name}.rs")), ChildAnchor::Stem));
                        targets.push((base.join(&name).join("mod.rs"), ChildAnchor::Directory));
                    }
                    if self.follow_unresolved_paths {
                        pending.extend(targets.iter().cloned());
                    }
                    // The evidence phase, or a second anchor, re-expands a
                    // file already met; a second anchor adds its own
                    // default targets to the same declaration.
                    match self.unresolved_paths.iter_mut().find(|known| {
                        known.declaring_file == file && known.line == line && known.name == name
                    }) {
                        Some(known) => {
                            for target in targets {
                                if !known.targets.contains(&target) {
                                    known.targets.push(target);
                                }
                            }
                        }
                        None => self.unresolved_paths.push(UnresolvedPath {
                            declaring_file: file.clone(),
                            line,
                            name,
                            targets,
                        }),
                    }
                }
            }
        }
        // A route walk's entries inherit the declaration they descend from.
        if let Some(tag) = tag {
            for entry in &pending {
                self.route_tags.entry(entry.clone()).or_insert(tag);
            }
        }
        self.queue.extend(pending);
        true
    }
}

/// Every file that a target of the package in `package_dir` (library, binary,
/// test, bench, example, build script) loads in some build: through `mod`
/// lines of any `cfg`, `#[path]`, and `include!`. Empty without a readable
/// package manifest.
pub(super) fn files_targets_may_load(
    workspace_root: &Path,
    package_dir: &Path,
) -> BTreeSet<PathBuf> {
    let Ok(mut walk) = PackageWalk::new(workspace_root, package_dir) else {
        return BTreeSet::new();
    };
    walk.follow_unresolved_paths = true;
    while walk.step(workspace_root, package_dir) {}
    walk.reached.into_keys().collect()
}

mod directory_modules;
pub(crate) use directory_modules::{
    directory_cache_paths, excludes_existing_tests, excludes_new_tests,
    is_declared_directory_module,
};
pub(super) use directory_modules::{directory_modules, is_directory_layout};

/// Positive module reach for the requested files of a manifest-side library.
/// Only an unambiguous declaration grants a repair spot. The orphan walk
/// also has to consider possible routes before it can rule a file out.
pub(super) fn declared_library_modules(
    workspace_root: &Path,
    lib: &Path,
    requested: Option<&BTreeSet<PathBuf>>,
    eligible: impl Fn(&Path) -> bool,
) -> BTreeSet<PathBuf> {
    declared_modules(
        workspace_root,
        lib,
        requested,
        eligible,
        None,
        crate::analysis::syntax::ModuleBuild::ManifestLibrary,
    )
}

fn declared_modules(
    workspace_root: &Path,
    lib: &Path,
    requested: Option<&BTreeSet<PathBuf>>,
    eligible: impl Fn(&Path) -> bool,
    directory: Option<&Path>,
    build: crate::analysis::syntax::ModuleBuild,
) -> BTreeSet<PathBuf> {
    use crate::analysis::syntax::{
        LibraryFile, LibraryModulePath, ModuleBuild, library_module_paths,
    };
    let mut reached = BTreeSet::new();
    let Some(package) = lib.parent() else {
        return reached;
    };
    let mut visited = BTreeSet::new();
    let mut pending = VecDeque::from([(lib.to_path_buf(), ChildAnchor::Directory)]);
    while !pending.is_empty() {
        // Only the first wave consists of the crate root. Its inner
        // attributes decide whether libtest supplies an entry point.
        let wave = if visited.is_empty() && matches!(build, ModuleBuild::Test) {
            ModuleBuild::TestRoot
        } else {
            build
        };
        // Files are chosen and read here; only their parses, most of a walk's
        // time, go to the workers.
        let (mut names, mut files) = (Vec::new(), Vec::new());
        while files.len() < LIBRARY_WAVE_FILES
            && let Some((file, anchor)) = pending.pop_front()
        {
            if visited.len() >= MAX_WALK_FILES {
                pending.clear();
                break;
            }
            if !visited.insert((file.clone(), anchor)) || !eligible(&file) {
                continue;
            }
            let SourceRead::Text(source) = read_source(workspace_root, &file) else {
                continue;
            };
            // Keep the leaf for the normal generated-source policy (including
            // an exact handwritten override), but never let a generated file
            // grant a directory exception to its own children.
            let descend = directory.is_none()
                || !crate::analysis::language::generated_module_source(&file, &source);
            let Some(directory) = file.parent().map(Path::to_path_buf) else {
                continue;
            };
            let default_directory = if anchor == ChildAnchor::Stem {
                file.with_extension("")
            } else {
                directory.clone()
            };
            files.push(LibraryFile {
                source,
                directory,
                default_directory,
            });
            names.push((file, descend));
        }
        for ((file, descend), paths) in names.into_iter().zip(library_module_paths(&files, wave)) {
            let Some(paths) = paths else {
                continue;
            };
            if requested.is_none_or(|files| files.contains(&file)) {
                reached.insert(file);
                if requested.is_some_and(|files| reached.len() == files.len()) {
                    return reached;
                }
            }
            if !descend {
                continue;
            }
            pending.extend(
                paths
                    .iter()
                    // A directory query only needs the route to that directory
                    // and the ordinary children declared below it.
                    .filter(|path| {
                        directory.is_none_or(|dir| {
                            matches!(path, LibraryModulePath::Default(stem)
                                if dir.starts_with(stem) || stem.starts_with(dir))
                        })
                    })
                    .filter_map(|path| declared_module_file(package, path)),
            );
        }
    }
    reached
}

/// The one file a declaration names, and how its own children are anchored.
fn declared_module_file(
    package: &Path,
    path: &crate::analysis::syntax::LibraryModulePath,
) -> Option<(PathBuf, ChildAnchor)> {
    use crate::analysis::syntax::LibraryModulePath;
    match path {
        LibraryModulePath::Default(stem) => {
            let stem = library_child_path(package, stem)?;
            let flat = stem.with_extension("rs");
            let nested = stem.join("mod.rs");
            match (is_file_at(&flat), is_file_at(&nested)) {
                (true, false) => Some((flat, ChildAnchor::Stem)),
                (false, true) => Some((nested, ChildAnchor::Directory)),
                _ => None,
            }
        }
        LibraryModulePath::Literal(file) => {
            let resolved = library_child_path(package, file)?;
            is_file_at(file).then_some((resolved, ChildAnchor::Directory))
        }
    }
}

/// Validate the spelling before collapsing `..`. A missing directory or a
/// symlink before it would otherwise turn a different file into positive evidence.
pub(super) fn library_child_path(package: &Path, path: &Path) -> Option<PathBuf> {
    let mut dir = package.to_path_buf();
    for component in path.parent()?.strip_prefix(package).ok()?.components() {
        match component {
            std::path::Component::Normal(name) => {
                dir.push(name);
                let real = crate::analysis::committed_source::entry_kind_at(&dir)
                    .is_ok_and(|kind| kind.is_dir());
                if !real {
                    return None;
                }
            }
            std::path::Component::ParentDir if dir != package => {
                dir.pop();
            }
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    Some(dir.join(path.file_name()?))
}

fn default_module_files(
    base: PathBuf,
    inline: &[String],
    name: &str,
) -> [(PathBuf, ChildAnchor); 2] {
    let base = inline.iter().fold(base, |base, segment| base.join(segment));
    [
        (base.join(format!("{name}.rs")), ChildAnchor::Stem),
        (base.join(name).join("mod.rs"), ChildAnchor::Directory),
    ]
}

/// Number of leading path components two paths share.
///
/// The directed walk calls this for every queued entry on every step, so
/// plain `/`-separated paths compare bytes instead of parsing components;
/// any other spelling takes the component comparison it equals.
fn shared_prefix_len(left: &Path, right: &Path) -> usize {
    match (plain_path_bytes(left), plain_path_bytes(right)) {
        (Some(left), Some(right)) => shared_plain_prefix_len(left, right),
        _ => left
            .components()
            .zip(right.components())
            .take_while(|(left, right)| left == right)
            .count(),
    }
}

/// The bytes of a path whose components are exactly its `/`-separated
/// segments: relative, non-empty segments, no `.` segment, no other
/// separator and no drive prefix. `None` for any path `components()` would
/// normalize or split differently.
fn plain_path_bytes(path: &Path) -> Option<&[u8]> {
    let bytes = path.to_str()?.as_bytes();
    let plain = !bytes.is_empty()
        && !bytes.contains(&b'\\')
        && !bytes.contains(&b':')
        && bytes
            .split(|byte| *byte == b'/')
            .all(|segment| !segment.is_empty() && segment != b".");
    plain.then_some(bytes)
}

fn shared_plain_prefix_len(left: &[u8], right: &[u8]) -> usize {
    let mut shared = 0;
    for (left, right) in left
        .split(|byte| *byte == b'/')
        .zip(right.split(|byte| *byte == b'/'))
    {
        if left != right {
            break;
        }
        shared += 1;
    }
    shared
}

/// The files a block-level or inline-module `#[path = "<path>"] mod` in
/// `file` can load (#19984). Outside an inline module the path is read
/// beside the file.
/// Inside `mod a { mod b { .. } }` rustc reads it below the directory those
/// modules own, `<module directory>/a/b/`, where the module directory is the
/// one the file's default children live in. An `include!`d fragment has two
/// possible module directories, so both targets are named.
fn block_path_targets(
    file: &Path,
    directory: &Path,
    anchor: ChildAnchor,
    inline: &[String],
    path: &Path,
) -> Vec<PathBuf> {
    if inline.is_empty() {
        return vec![lexical(&directory.join(path))];
    }
    child_bases(file, directory, anchor)
        .into_iter()
        .map(|base| {
            let base = inline.iter().fold(base, |base, segment| base.join(segment));
            lexical(&base.join(path))
        })
        .collect()
}

/// The anchor the escaping scan seeds an `InlinePath` edge of `file`
/// from. That scan does not know how the file is loaded, so it reads the
/// layout: a crate root, a `mod.rs`, a `src/bin` file or a file directly
/// in a target directory owns its directory, and an ordinary module file
/// owns its stem directory (#19984). A `#[path]`-loaded file looks
/// ordinary here and seeds the stem base; a package walk that loads such
/// a file still resolves its beside-file target with the right anchor.
fn inline_seed_anchor(file: &Path) -> ChildAnchor {
    let file_name = file.file_name().and_then(|name| name.to_str());
    if matches!(
        file_name,
        Some("mod.rs" | "lib.rs" | "main.rs" | "build.rs")
    ) {
        return ChildAnchor::Directory;
    }
    let parent = file.parent().unwrap_or_else(|| Path::new(""));
    let parent_name = parent.file_name().and_then(|name| name.to_str());
    let grandparent_name = parent
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str());
    if matches!(parent_name, Some("tests" | "benches" | "examples"))
        || (parent_name == Some("bin") && grandparent_name == Some("src"))
    {
        return ChildAnchor::Directory;
    }
    ChildAnchor::Stem
}

/// The directories a file's default `mod name;` children resolve under.
fn child_bases(file: &Path, directory: &Path, anchor: ChildAnchor) -> Vec<PathBuf> {
    let stem_dir = file
        .file_stem()
        .map(|stem| directory.join(stem))
        .unwrap_or_else(|| directory.to_path_buf());
    let is_mod_rs = file.file_name().is_some_and(|name| name == "mod.rs");
    match anchor {
        ChildAnchor::Directory => vec![directory.to_path_buf()],
        ChildAnchor::Stem if is_mod_rs => vec![directory.to_path_buf()],
        ChildAnchor::Stem => vec![stem_dir],
        ChildAnchor::Included => vec![directory.to_path_buf(), stem_dir],
    }
}

/// The persisted module-tree scans of one cache directory (#9794). The walk
/// scans every module file it reaches, which is most of a warm check's parse
/// work; a scan is a pure function of the text, so one found under the
/// text's content key replaces the parse. New scans are written back once
/// per evidence pass; the bundle is capped, favoring the newest scans.
struct ScanStore {
    cache: RepoModuleTreeScanCache,
    state: Mutex<ScanStoreState>,
}

#[derive(Default)]
struct ScanStoreState {
    loaded: BTreeMap<String, RustModuleTreeScan>,
    used: BTreeMap<String, RustModuleTreeScan>,
    dirty: bool,
}

/// `text`'s module-tree edges, from the stored scans of `workspace_root` when
/// they hold it (#11613). [`keep_module_tree_scans`] writes the new ones.
pub(crate) fn stored_module_tree_edges(
    workspace_root: &Path,
    text: &str,
) -> Vec<RustModuleTreeEdge> {
    rust_module_tree_edges(text, |text| scan_store(workspace_root).scan(text))
}

/// Writes the scans made since the last write, for the next run.
pub(crate) fn keep_module_tree_scans(workspace_root: &Path) {
    scan_store(workspace_root).flush();
}

fn scan_store(workspace_root: &Path) -> Arc<ScanStore> {
    static STORES: OnceLock<Mutex<HashMap<PathBuf, Arc<ScanStore>>>> = OnceLock::new();
    let cache = RepoModuleTreeScanCache::at(workspace_root);
    let dir = cache.entry_dir().0;
    let mut stores = STORES
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    Arc::clone(stores.entry(dir).or_insert_with(|| {
        let loaded = cache.load();
        Arc::new(ScanStore {
            cache,
            state: Mutex::new(ScanStoreState {
                loaded,
                ..ScanStoreState::default()
            }),
        })
    }))
}

impl ScanStore {
    fn state(&self) -> std::sync::MutexGuard<'_, ScanStoreState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn scan(&self, text: &str) -> RustModuleTreeScan {
        let key = module_tree_scan_key(text);
        {
            let state = self.state();
            if let Some(found) = state.used.get(&key).or_else(|| state.loaded.get(&key)) {
                return found.clone();
            }
        }
        let scan = rust_module_tree_scan(text);
        let mut state = self.state();
        // A write that keeps failing must not let this run's scans grow
        // without bound; past the cap the scan is simply not kept.
        if state.used.len() < MODULE_TREE_SCAN_CACHE_MAX_ENTRIES {
            state.used.insert(key, scan.clone());
            state.dirty = true;
        }
        scan
    }

    /// Writes the bundle when this run scanned something it did not hold.
    /// Best effort: a cache that cannot be written leaves the next run to
    /// scan from source, as before.
    fn flush(&self) {
        let merged = {
            let mut state = self.state();
            if !state.dirty {
                return;
            }
            state.dirty = false;
            let mut merged = state.used.clone();
            if merged.len() < MODULE_TREE_SCAN_CACHE_MAX_ENTRIES {
                for (key, scan) in &state.loaded {
                    if merged.len() >= MODULE_TREE_SCAN_CACHE_MAX_ENTRIES {
                        break;
                    }
                    merged.entry(key.clone()).or_insert_with(|| scan.clone());
                }
            }
            merged
        };
        if self.cache.store(&merged).is_ok() {
            // Everything now lives in `loaded`; the next pass starts a fresh
            // `used`, so a long-lived process holds each scan once.
            let mut state = self.state();
            state.loaded = merged;
            state.used.clear();
        }
    }
}

enum SourceRead {
    Text(String),
    Absent,
    /// Read, but not UTF-8 (after any byte-order mark).
    NotUtf8,
    Unreadable,
}

/// Whether `file`, anchored at the workspace root as the walks spell their
/// files, lies outside the workspace: not below the root, or below it only
/// through a leading `..` (a relative root).
fn outside_workspace(workspace_root: &Path, file: &Path) -> bool {
    match file.strip_prefix(lexical(&normalize(workspace_root))) {
        Ok(relative) => relative
            .components()
            .any(|component| component == std::path::Component::ParentDir),
        Err(_) => true,
    }
}

/// One module file's read, scanned when it held text.
#[derive(Debug)]
enum ModuleRead {
    Scanned(RustModuleTreeScan),
    Absent,
    Unreadable,
}

fn read_module(workspace_root: &Path, file: &Path) -> ModuleRead {
    match read_source(workspace_root, file) {
        SourceRead::Text(source) => ModuleRead::Scanned(scan_store(workspace_root).scan(&source)),
        SourceRead::Absent => ModuleRead::Absent,
        // A package walk keeps a non-UTF-8 module as doubt: it is still a
        // file the walk could not read as its target compiles it.
        SourceRead::NotUtf8 | SourceRead::Unreadable => ModuleRead::Unreadable,
    }
}

/// Reads a module file through the same committed-source view the analysis
/// reads, so a committed-history diff walks HEAD content.
fn read_source(workspace_root: &Path, file: &Path) -> SourceRead {
    let root = lexical(&normalize(workspace_root));
    crate::analysis::input_boundary::observe_module_read(
        workspace_root,
        file,
        file.strip_prefix(&root).is_err(),
    );
    let bytes = match file.strip_prefix(&root) {
        Ok(relative) => {
            match crate::analysis::committed_source::read_source_bytes(workspace_root, relative) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => return SourceRead::Absent,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return SourceRead::Absent;
                }
                Err(_) => return SourceRead::Unreadable,
            }
        }
        // A module outside the analyzed workspace still belongs to the tree.
        Err(_) => match crate::bounded_input::read_repository_file_bytes(file) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return SourceRead::Absent;
            }
            Err(_) => return SourceRead::Unreadable,
        },
    };
    // rustc drops a leading UTF-8 byte-order mark before lexing. Left in
    // place the stray `U+FEFF` is a parse error, the module scan came back
    // empty, and the file's `mod`/`#[path]` edges vanished from the tree.
    let mut bytes = bytes;
    // `include!` fragments are lexed as Rust whatever their extension; only
    // manifests are read as TOML.
    if file.extension().is_none_or(|ext| ext != "toml") && bytes.starts_with(b"\xEF\xBB\xBF") {
        bytes.drain(..3);
    }
    match String::from_utf8(bytes) {
        Ok(text) => SourceRead::Text(text),
        Err(_) => SourceRead::NotUtf8,
    }
}

#[cfg(test)]
mod tests;
