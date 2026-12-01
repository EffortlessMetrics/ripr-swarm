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
//! literal `include!` edges, and records two facts on the source-role
//! context:
//!
//! - **orphans**: the owning package's walk is complete and does not reach
//!   the file, so no target compiles it. It seeds no probes.
//! - **external module sources**: a package whose `[lib]`/`[[bin]]` root sits
//!   outside its own directory reaches the file from that root, or the
//!   owning package's production root reaches it through `#[path]` from
//!   outside `src/` (#15264). It seeds.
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

use std::collections::{BTreeMap, BTreeSet, HashMap};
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
use crate::analysis::syntax::{RustModuleTreeEdge, RustModuleTreeScan, rust_module_tree_scan};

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
    let mut external_packages = BTreeMap::new();
    let mut walks: BTreeMap<PathBuf, Option<PackageWalk>> = BTreeMap::new();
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
        for dir in &owners {
            let Some(walk) = walks
                .entry(dir.clone())
                .or_insert_with(|| PackageWalk::new(workspace_root, dir))
                .as_mut()
            else {
                // A workspace-only manifest compiles nothing; anything else
                // without a readable package is unknown.
                owner_proves_unreached &= is_workspace_only_manifest(workspace_root, dir);
                continue;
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
                    reached = true;
                }
                None => owner_proves_unreached &= walk.proves_unreached(),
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
        for package_dir in &declarers {
            let Some(walk) = walks
                .entry(package_dir.clone())
                .or_insert_with(|| PackageWalk::new(workspace_root, package_dir))
                .as_mut()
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
                    listing
                        .as_ref()
                        .and_then(|listing| EscapingReach::scan(workspace_root, listing))
                })
                .as_mut()
                .is_some_and(|reach| reach.proves_unreached(workspace_root, &targets))
        {
            context.module_graph_orphans.insert(relative);
        } else if !reached {
            // No resolved edge reaches the file. The owners' walks are
            // exhausted, so every unresolved `#[path]` they could meet is
            // recorded; one that spells a route to the file is named.
            let route = owners.iter().find_map(|dir| {
                walks
                    .get_mut(dir)?
                    .as_mut()?
                    .unresolved_route_to(workspace_root, &targets)
            });
            // A resolved `#[path]` or `include!` in another package can still
            // compile the file with a context of its own.
            let reached_from_outside = route.is_some()
                && resolved_escaping
                    .get_or_insert_with(|| {
                        listing.as_ref().and_then(|listing| {
                            EscapingReach::scan_resolved(workspace_root, listing)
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

/// Whether the escaping scan skips `dir`: VCS metadata, and Cargo's build
/// output (`target` beside a manifest). Anything else is scanned, so a
/// source module that happens to be named `node_modules` or sits in a
/// `target` directory no manifest owns is still seen.
fn escaping_scan_skips(dir: &Path) -> bool {
    match dir.file_name().and_then(|name| name.to_str()) {
        Some(".git") => true,
        Some("target") => dir
            .parent()
            .is_some_and(|parent| parent.join("Cargo.toml").is_file()),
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
}

/// Complete manifest-directory inventory for negative target-identity checks.
/// Reuse the bounded module-graph listing, including normally skipped source
/// directories and the committed-source missing-file guard. A symlink can
/// hide another manifest owner, so it cannot establish a closed inventory.
pub(crate) fn target_manifest_directories(workspace_root: &Path) -> Option<Vec<PathBuf>> {
    // A declared Cargo package may itself live below `target/`; generated
    // output exclusions cannot establish absence of an importable owner.
    let listing = list_workspace_including_targets(workspace_root, true)?;
    listing
        .symlink_targets
        .is_empty()
        .then_some(listing.manifest_dirs)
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
    list_workspace_from(analysis_root, false, directories)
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
    list_workspace_from(
        workspace_root,
        include_targets,
        vec![lexical(&normalize(workspace_root))],
    )
}

fn list_workspace_from(
    workspace_root: &Path,
    include_targets: bool,
    mut pending: Vec<PathBuf>,
) -> Option<WorkspaceListing> {
    if !crate::analysis::committed_source::committed_workspace_paths_missing_on_disk(workspace_root)
        .is_empty()
    {
        return None;
    }
    let mut listing = WorkspaceListing {
        rust_files: Vec::new(),
        manifest_dirs: Vec::new(),
        symlink_targets: Vec::new(),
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
        for entry in std::fs::read_dir(read_from).ok()? {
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
                }
            } else if file_type.is_dir() {
                if !escaping_scan_skips(&path) || (include_targets && entry.file_name() != ".git") {
                    pending.push(path);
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

/// Whether `dir/Cargo.toml` is a virtual workspace manifest, which compiles
/// nothing. A missing, invalid or legacy `[project]` manifest is not.
fn is_workspace_only_manifest(workspace_root: &Path, dir: &Path) -> bool {
    let SourceRead::Text(text) = read_source(workspace_root, &dir.join("Cargo.toml")) else {
        return false;
    };
    // Cargo still builds a legacy `[project]` table, so only a manifest with
    // `[workspace]` and neither table is workspace-only.
    toml::from_str::<toml::Value>(&text).is_ok_and(|value| {
        value.get("workspace").is_some()
            && value.get("package").is_none()
            && value.get("project").is_none()
    })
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
    fn scan(workspace_root: &Path, listing: &WorkspaceListing) -> Option<Self> {
        Self::scan_edges(workspace_root, listing, true)
    }

    /// Like [`Self::scan`], but walks the resolved edges even when some
    /// file scans incompletely. It can show a file reached from outside the
    /// asked walks, never that one is unreached.
    fn scan_resolved(workspace_root: &Path, listing: &WorkspaceListing) -> Option<Self> {
        Self::scan_edges(workspace_root, listing, false)
    }

    fn scan_edges(
        workspace_root: &Path,
        listing: &WorkspaceListing,
        require_complete: bool,
    ) -> Option<Self> {
        let mut roots = Vec::new();
        for file in &listing.rust_files {
            let source = match read_source(workspace_root, file) {
                SourceRead::Text(source) => source,
                SourceRead::Absent => continue,
                SourceRead::Unreadable => return None,
            };
            // Without a macro call, a `path` or an `include`, a file can
            // neither declare an escaping edge nor hide one.
            if !source.contains('!') && !source.contains("path") && !source.contains("include") {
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
                    RustModuleTreeEdge::Include(target) => {
                        roots.push((lexical(&directory.join(target)), ChildAnchor::Included));
                    }
                    RustModuleTreeEdge::Default { .. }
                    | RustModuleTreeEdge::UnresolvedPath { .. } => {}
                }
            }
        }
        Some(Self {
            walk: PackageWalk::from_loaded_files(roots),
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
        let Some((manifest_text, manifest)) = read_manifest(workspace_root, &package_dir) else {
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

/// The package manifest text and its parsed value, or `None` for a missing,
/// invalid or virtual (workspace-only) manifest, which compiles nothing.
/// Read through the same committed-source view as the module files, so a
/// dirty manifest cannot describe a different crate than the sources walked.
fn read_manifest(workspace_root: &Path, package_dir: &Path) -> Option<(String, toml::Value)> {
    let SourceRead::Text(text) = read_source(workspace_root, &package_dir.join("Cargo.toml"))
    else {
        return None;
    };
    let value = toml::from_str::<toml::Value>(&text).ok()?;
    value.get("package")?;
    Some((text, value))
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
    // A package has one library: a declared `[lib] path` replaces
    // `src/lib.rs` as the root. A `path` that is not a string keeps the
    // default, so an unreadable declaration never drops a real root.
    let custom_lib_path = manifest
        .get("lib")
        .and_then(|lib| lib.get("path"))
        .and_then(toml::Value::as_str)
        .is_some_and(|path| !path.trim().is_empty());
    // `autolib = false` drops the inferred library unless a `[lib]` table
    // still declares one, whose path then defaults to `src/lib.rs` (#15877).
    let package = manifest.get("package");
    let discovers = |key: &str| {
        package
            .and_then(|package| package.get(key))
            .and_then(toml::Value::as_bool)
            != Some(false)
    };
    if !custom_lib_path && (discovers("autolib") || manifest.get("lib").is_some()) {
        roots.insert(src.join("lib.rs"));
    }
    if discovers_targets(manifest, "autobins", "bin") {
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
/// (#15877); a manifest without `edition` is edition 2015. An inherited or
/// unreadable edition keeps discovery on, so an unknown edition never drops
/// a root.
pub(crate) fn discovers_targets(manifest: &toml::Value, auto_key: &str, section: &str) -> bool {
    let package = manifest.get("package");
    if let Some(explicit) = package
        .and_then(|package| package.get(auto_key))
        .and_then(toml::Value::as_bool)
    {
        return explicit;
    }
    let edition_2015 = match package.and_then(|package| package.get("edition")) {
        None => true,
        Some(edition) => edition.as_str() == Some("2015"),
    };
    let declares_kind = manifest
        .get(section)
        .and_then(toml::Value::as_array)
        .is_some_and(|targets| !targets.is_empty());
    !(edition_2015 && declares_kind)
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
        if discovers_targets(manifest, auto_key, section) {
            roots.extend(autodiscovered(&dir));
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

/// Whether a candidate target root exists in the committed-source view the
/// walk reads: `None` when it cannot be read.
fn root_present(workspace_root: &Path, file: &Path) -> Option<bool> {
    match read_source(workspace_root, file) {
        SourceRead::Text(_) => Some(true),
        SourceRead::Absent => Some(false),
        SourceRead::Unreadable => None,
    }
}

/// Cargo's autodiscovery shapes under one directory: `<dir>/<name>.rs` and
/// `<dir>/<name>/main.rs`.
fn autodiscovered(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            roots.push(path.join("main.rs"));
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            roots.push(path);
        }
    }
    roots
}

impl PackageWalk {
    /// A walk over the package in `package_dir`, or `None` when the
    /// directory holds no package manifest.
    fn new(workspace_root: &Path, package_dir: &Path) -> Option<Self> {
        let (manifest_text, manifest) = read_manifest(workspace_root, package_dir)?;
        let production_roots = production_roots(workspace_root, &manifest, package_dir);
        let evidence_roots = evidence_roots(workspace_root, &manifest, &manifest_text, package_dir);
        let production_root_read =
            manifest_rules_out_production(workspace_root, &manifest, package_dir);
        let package_dir = lexical(&normalize(package_dir));
        Some(Self {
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
        let production: Vec<(PathBuf, ChildAnchor)> = self.queue.drain(..).collect();
        self.queue = evidence;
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
        let leftover: Vec<(PathBuf, ChildAnchor)> = self.queue.drain(..).collect();
        self.phase = Origin::Production;
        self.visited.clear();
        self.queue = roots;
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
        let unscanned = |queued: &&PathBuf| {
            queued.as_path() != file
                && !self.scans.contains_key(*queued)
                && !self.read_ahead.contains_key(*queued)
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
            if !self.read_ahead.contains_key(&file) {
                self.scan_ahead(workspace_root, target, &file);
            }
            let read = self
                .read_ahead
                .remove(&file)
                .unwrap_or_else(|| read_module(workspace_root, &file));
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

/// Positive module reach for the requested files of a manifest-side library.
/// Only an unambiguous declaration grants a repair spot. The orphan walk
/// also has to consider possible routes before it can rule a file out.
pub(super) fn declared_library_modules(
    workspace_root: &Path,
    lib: &Path,
    requested: Option<&BTreeSet<PathBuf>>,
    eligible: impl Fn(&Path) -> bool,
) -> BTreeSet<PathBuf> {
    use crate::analysis::syntax::{LibraryModulePath, library_module_paths};
    let mut reached = BTreeSet::new();
    let Some(package) = lib.parent() else {
        return reached;
    };
    let mut visited = BTreeSet::new();
    let mut pending = vec![(lib.to_path_buf(), ChildAnchor::Directory)];
    while let Some((file, anchor)) = pending.pop() {
        if visited.len() >= MAX_WALK_FILES {
            break;
        }
        if !visited.insert((file.clone(), anchor)) || !eligible(&file) {
            continue;
        }
        let SourceRead::Text(source) = read_source(workspace_root, &file) else {
            continue;
        };
        let Some(directory) = file.parent() else {
            continue;
        };
        let default_directory = if anchor == ChildAnchor::Stem {
            file.with_extension("")
        } else {
            directory.to_path_buf()
        };
        let Some(paths) = library_module_paths(&source, directory, &default_directory) else {
            continue;
        };
        if requested.is_none_or(|files| files.contains(&file)) {
            reached.insert(file.clone());
            if requested.is_some_and(|files| reached.len() == files.len()) {
                break;
            }
        }
        for path in paths {
            match path {
                LibraryModulePath::Default(stem) => {
                    let Some(stem) = library_child_path(package, &stem) else {
                        continue;
                    };
                    let flat = stem.with_extension("rs");
                    let nested = stem.join("mod.rs");
                    match (flat.is_file(), nested.is_file()) {
                        (true, false) => pending.push((flat, ChildAnchor::Stem)),
                        (false, true) => pending.push((nested, ChildAnchor::Directory)),
                        _ => {}
                    }
                }
                LibraryModulePath::Literal(file) => {
                    if let Some(resolved) = library_child_path(package, &file)
                        && file.is_file()
                    {
                        pending.push((resolved, ChildAnchor::Directory));
                    }
                }
            }
        }
    }
    reached
}

/// Validate the spelling before collapsing `..`. A missing directory or a
/// symlink before it would otherwise turn a different file into positive evidence.
pub(super) fn library_child_path(package: &Path, path: &Path) -> Option<PathBuf> {
    let mut dir = package.to_path_buf();
    for component in path.parent()?.strip_prefix(package).ok()?.components() {
        match component {
            std::path::Component::Normal(name) => {
                dir.push(name);
                if !std::fs::symlink_metadata(&dir).ok()?.is_dir() {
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
    Unreadable,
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
        SourceRead::Unreadable => ModuleRead::Unreadable,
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
        Err(_) => match std::fs::read(file) {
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
        Err(_) => SourceRead::Unreadable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_prefix_len_matches_the_component_comparison() {
        let paths = [
            "crates/a/src/lib.rs",
            "crates/a/src/lib/mod.rs",
            "crates/a/src/libx.rs",
            "crates/ab/src/lib.rs",
            "crates/a",
            "crates/a/",
            "./crates/a/src/lib.rs",
            "crates/./a/src/lib.rs",
            "crates//a/src/lib.rs",
            "/abs/crates/a/src/lib.rs",
            "src/lib.rs",
            "src",
            "",
        ];
        for left in paths {
            for right in paths {
                let (left, right) = (Path::new(left), Path::new(right));
                let expected = left
                    .components()
                    .zip(right.components())
                    .take_while(|(left, right)| left == right)
                    .count();
                assert_eq!(
                    shared_prefix_len(left, right),
                    expected,
                    "{left:?} vs {right:?}"
                );
            }
        }
    }

    #[test]
    fn workspace_listing_reads_a_root_given_as_the_current_directory() -> Result<(), String> {
        // #6965: `ripr check` from the workspace directory passes an empty
        // root. The listing must still read it, with entries spelled
        // relative to it, or no orphan verdict can ever be proved.
        // `cargo test` runs in the package directory; the lock keeps a
        // test that changes it from racing this read.
        let _cwd = crate::testing::cwd_lock::hold_cwd();
        let listing = list_workspace(Path::new(""))
            .ok_or_else(|| "the current directory must be listed".to_string())?;
        assert!(
            listing
                .rust_files
                .iter()
                .any(|file| file == Path::new("src/lib.rs")),
            "entries keep the root-relative spelling"
        );
        assert!(
            listing
                .manifest_dirs
                .iter()
                .any(|dir| dir.as_os_str().is_empty())
        );
        Ok(())
    }

    fn fixture(name: &str, files: &[(&str, &str)]) -> Result<PathBuf, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("ripr-module-graph-{name}-{stamp}"));
        for (path, text) in files {
            let path = root.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&path, text).map_err(|error| error.to_string())?;
        }
        Ok(root)
    }

    fn evidence_for(root: &Path, candidates: &[&str]) -> SourceRoleContext {
        let mut context = SourceRoleContext::empty();
        apply_module_graph_evidence(root, &mut context, candidates.iter().map(Path::new));
        context
    }

    const MANIFEST: &str = "[package]\nname='tree'\nversion='0.1.0'\nedition='2021'\n";

    #[test]
    fn read_ahead_holds_at_most_its_pending_limit() -> Result<(), String> {
        let mut files = vec![("Cargo.toml".to_owned(), MANIFEST.to_owned())];
        let mut lib = String::new();
        for index in 0..12 {
            lib.push_str(&format!("mod m{index:02};\n"));
            files.push((format!("src/m{index:02}.rs"), String::new()));
        }
        files.push(("src/lib.rs".to_owned(), lib));
        let files = files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect::<Vec<_>>();
        let root = fixture("read-ahead-limit", &files)?;
        let package = lexical(&normalize(&root));
        let path = |relative: &str| lexical(&normalize(&root.join(relative)));
        let mut unbounded = PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        assert!(unbounded.find(&root, &[path("src/m00.rs")]).is_some());
        assert!(
            unbounded.read_ahead.len() > 2,
            "fixture control: the default limit reads more than two siblings ahead"
        );
        let mut bounded = PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        bounded.pending_read_ahead_limit = 2;
        assert!(bounded.find(&root, &[path("src/m00.rs")]).is_some());
        assert!(
            bounded.read_ahead.len() <= 2,
            "{}",
            bounded.read_ahead.len()
        );
        assert_eq!(bounded.find(&root, &[path("src/missing.rs")]), None);
        assert!(bounded.read_ahead.is_empty());
        // The bound changes what is read early, not what the walk expands.
        assert_eq!(unbounded.find(&root, &[path("src/missing.rs")]), None);
        assert_eq!(
            bounded.scans.keys().collect::<Vec<_>>(),
            unbounded.scans.keys().collect::<Vec<_>>()
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn walk_serves_a_stored_scan_instead_of_parsing_the_file() -> Result<(), String> {
        // The stored scan for `mod a;` is forged to declare `forged`, which
        // the text does not: the walk reaching `forged.rs` proves the bundle,
        // not a parse, supplied the edges. A second workspace with the same
        // files and no bundle is the control. The bundle is written before
        // the first scan because a process loads each directory's bundle once.
        let lib = "mod a;\n";
        let files = [
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", lib),
            ("src/a.rs", ""),
            ("src/forged.rs", ""),
        ];
        let reaches_forged = |name: &str, seed: bool| -> Result<Option<Origin>, String> {
            let root = fixture(name, &files)?;
            if seed {
                let mut forged = rust_module_tree_scan(lib);
                forged.edges.push(RustModuleTreeEdge::Default {
                    inline: Vec::new(),
                    name: "forged".to_string(),
                });
                RepoModuleTreeScanCache::at(&root)
                    .store(&BTreeMap::from([(module_tree_scan_key(lib), forged)]))?;
            }
            let package = lexical(&normalize(&root));
            let target = lexical(&normalize(&root.join("src/forged.rs")));
            let mut walk = PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
            let origin = walk.find(&root, &[target]);
            std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
            Ok(origin)
        };
        assert_ne!(
            reaches_forged("stored-scan-control", false)?,
            Some(Origin::Production),
            "control: no module declares forged.rs"
        );
        assert_eq!(
            reaches_forged("stored-scan-seeded", true)?,
            Some(Origin::Production)
        );
        Ok(())
    }

    #[test]
    fn evidence_pass_stores_the_scans_it_made_for_the_next_run() -> Result<(), String> {
        let lib = "mod a;\n";
        let root = fixture(
            "stores-scans",
            &[
                ("Cargo.toml", MANIFEST),
                ("src/lib.rs", lib),
                ("src/a.rs", ""),
            ],
        )?;
        evidence_for(&root, &["src/a.rs"]);
        let stored = RepoModuleTreeScanCache::at(&root).load();
        assert_eq!(
            stored.get(&module_tree_scan_key(lib)),
            Some(&rust_module_tree_scan(lib))
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn read_ahead_leaves_completeness_to_the_files_the_walk_expands() -> Result<(), String> {
        // `zz.rs` is not UTF-8, so expanding it makes the walk incomplete.
        // Reading it ahead must not: the walk finds `a.rs` first.
        let root = fixture(
            "read-ahead",
            &[
                ("Cargo.toml", MANIFEST),
                ("src/lib.rs", "mod a;\nmod zz;\n"),
                ("src/a.rs", ""),
            ],
        )?;
        std::fs::write(root.join("src/zz.rs"), [0xff_u8, 0xfe])
            .map_err(|error| error.to_string())?;
        let package = lexical(&normalize(&root));
        let path = |relative: &str| lexical(&normalize(&root.join(relative)));
        let mut walk = PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        assert_eq!(
            walk.find(&root, &[path("src/a.rs")]),
            Some(Origin::Production)
        );
        assert!(
            walk.read_ahead.contains_key(&path("src/zz.rs")),
            "fixture control: the unreadable sibling was read ahead"
        );
        assert!(!walk.scans.contains_key(&path("src/zz.rs")));
        assert!(walk.complete, "a file read ahead but never expanded");
        // Exhausting the walk expands `zz.rs`, and only then does it count.
        assert_eq!(walk.find(&root, &[path("src/missing.rs")]), None);
        assert!(walk.scans.contains_key(&path("src/zz.rs")));
        assert!(!walk.complete);
        assert!(!walk.proves_unreached());
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn walk_follows_mod_rs_bin_roots_and_evidence_roots() -> Result<(), String> {
        let root = fixture(
            "anchors",
            &[
                ("Cargo.toml", MANIFEST),
                ("src/lib.rs", "pub mod a;\n"),
                ("src/a/mod.rs", "pub mod b;\n"),
                ("src/a/b.rs", ""),
                ("src/bin/tool.rs", "mod cli;\nfn main() {}\n"),
                ("src/bin/cli.rs", ""),
                (
                    "tests/it.rs",
                    "#[path = \"../src/shared_by_tests.rs\"]\nmod shared;\n",
                ),
                ("src/shared_by_tests.rs", ""),
                ("src/orphan.rs", ""),
                ("src/a/orphan.rs", ""),
            ],
        )?;
        let context = evidence_for(
            &root,
            &[
                "src/a/b.rs",
                "src/bin/cli.rs",
                "src/shared_by_tests.rs",
                "src/orphan.rs",
                "src/a/orphan.rs",
            ],
        );
        assert_eq!(
            context.module_graph_orphans,
            BTreeSet::from([
                PathBuf::from("src/a/orphan.rs"),
                PathBuf::from("src/orphan.rs")
            ])
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn walk_expands_a_file_under_every_anchor_that_reaches_it() -> Result<(), String> {
        // `foo.rs` is both `mod foo;` (children under `src/foo/`) and a
        // `#[path]` module (children beside it): rustc compiles both.
        let root = fixture(
            "two-anchors",
            &[
                ("Cargo.toml", MANIFEST),
                (
                    "src/lib.rs",
                    "mod foo;\n#[path = \"foo.rs\"]\nmod foo_again;\n",
                ),
                ("src/foo.rs", "mod bar;\n"),
                ("src/foo/bar.rs", ""),
                ("src/bar.rs", ""),
            ],
        )?;
        let context = evidence_for(&root, &["src/foo/bar.rs", "src/bar.rs"]);
        assert!(context.module_graph_orphans.is_empty(), "{context:?}");
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn another_packages_path_edge_and_unknown_macros_block_the_orphan_verdict() -> Result<(), String>
    {
        // Crate `a` compiles `b/src/proto.rs` through `#[path]`; `b` never
        // declares it. `c` calls a dependency's item macro, which may
        // expand to `mod generated;`. Neither file is an orphan; `b`'s
        // undeclared `stray.rs` still is.
        let root = fixture(
            "cross-package",
            &[
                ("a/Cargo.toml", MANIFEST),
                (
                    "a/src/lib.rs",
                    "#[path = \"../../b/src/proto.rs\"]\nmod proto;\n",
                ),
                ("b/Cargo.toml", MANIFEST),
                ("b/src/lib.rs", ""),
                ("b/src/proto.rs", ""),
                ("b/src/stray.rs", ""),
                ("c/Cargo.toml", MANIFEST),
                ("c/src/lib.rs", "decl::declare_mod!(generated);\n"),
                ("c/src/generated.rs", ""),
            ],
        )?;
        let context = evidence_for(
            &root,
            &["b/src/proto.rs", "b/src/stray.rs", "c/src/generated.rs"],
        );
        // `c`'s macro could equally expand to a `#[path]` into `b`, so it
        // leaves every verdict in the workspace unknown.
        assert!(
            context.module_graph_orphans.is_empty(),
            "{:?}",
            context.module_graph_orphans
        );
        std::fs::remove_file(root.join("c/src/lib.rs")).map_err(|error| error.to_string())?;
        let context = evidence_for(
            &root,
            &["b/src/proto.rs", "b/src/stray.rs", "c/src/generated.rs"],
        );
        assert_eq!(
            context.module_graph_orphans,
            BTreeSet::from([PathBuf::from("b/src/stray.rs")])
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn walk_proves_nothing_without_a_readable_production_root() -> Result<(), String> {
        // No `src/lib.rs`, `src/main.rs` or declared root: the tree is
        // unknown, so a loose `src/` file keeps the layout rule.
        let root = fixture(
            "no-root",
            &[("Cargo.toml", MANIFEST), ("src/a.rs", ""), ("src/b.rs", "")],
        )?;
        let context = evidence_for(&root, &["src/a.rs"]);
        assert!(context.module_graph_orphans.is_empty());
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn walk_proves_nothing_for_virtual_or_missing_manifests() -> Result<(), String> {
        let root = fixture(
            "virtual",
            &[
                ("Cargo.toml", "[workspace]\nmembers=[]\n"),
                ("src/lib.rs", ""),
                ("src/orphan.rs", ""),
                ("loose/src/lib.rs", ""),
                ("loose/src/orphan.rs", ""),
            ],
        )?;
        let context = evidence_for(&root, &["src/orphan.rs", "loose/src/orphan.rs"]);
        assert!(context.module_graph_orphans.is_empty());
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn another_packages_path_target_blocks_its_children_and_cfg_attr_paths() -> Result<(), String> {
        // Exact-head review on #4556: crate `a` compiles `b/src/proto/mod.rs`
        // through `#[path]`, so its child `inner.rs` is compiled too; and a
        // `cfg_attr` path cannot be resolved, so it blocks every verdict.
        // `b/src/stray.rs` sits outside the reached directory and stays an
        // orphan while only the plain `#[path]` exists.
        let root = fixture(
            "path-children",
            &[
                ("a/Cargo.toml", MANIFEST),
                (
                    "a/src/lib.rs",
                    "#[path = \"../../b/src/proto/mod.rs\"]\nmod proto;\n",
                ),
                ("b/Cargo.toml", MANIFEST),
                ("b/src/lib.rs", ""),
                ("b/src/proto/mod.rs", "pub mod inner;\n"),
                ("b/src/proto/inner.rs", ""),
                ("b/src/stray.rs", ""),
            ],
        )?;
        let context = evidence_for(&root, &["b/src/proto/inner.rs", "b/src/stray.rs"]);
        assert_eq!(
            context.module_graph_orphans,
            BTreeSet::from([PathBuf::from("b/src/stray.rs")])
        );
        std::fs::write(
            root.join("a/src/lib.rs"),
            "#[cfg_attr(unix, path = \"../../b/src/stray.rs\")]\nmod plat;\n",
        )
        .map_err(|error| error.to_string())?;
        let context = evidence_for(&root, &["b/src/stray.rs"]);
        assert!(
            context.module_graph_orphans.is_empty(),
            "an unresolved `cfg_attr` path must block the verdict: {:?}",
            context.module_graph_orphans
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn package_nested_in_a_tests_directory_is_asked_too() -> Result<(), String> {
        // Exact-head review on #4556: the layout owner of
        // `tests/harness/helpers.rs` is the root package, but the nearest
        // manifest's `[lib]` compiles it.
        let root = fixture(
            "nested-harness",
            &[
                (
                    "Cargo.toml",
                    "[package]\nname='root'\nversion='0.1.0'\nedition='2021'\n[workspace]\nmembers=['tests/harness']\n",
                ),
                ("src/lib.rs", ""),
                (
                    "tests/harness/Cargo.toml",
                    "[package]\nname='harness'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib.rs'\n",
                ),
                ("tests/harness/lib.rs", "pub mod helpers;\n"),
                ("tests/harness/helpers.rs", ""),
                ("tests/harness/stray.rs", ""),
            ],
        )?;
        let context = evidence_for(
            &root,
            &["tests/harness/helpers.rs", "tests/harness/stray.rs"],
        );
        assert_eq!(
            context.module_graph_orphans,
            BTreeSet::from([PathBuf::from("tests/harness/stray.rs")])
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn escaping_edges_from_target_dirs_test_targets_and_includes_block_verdicts()
    -> Result<(), String> {
        // Re-review on #4556. Each case compiles a file its owning package
        // never declares; a true orphan beside it stays an orphan.
        let root = fixture(
            "escape-shapes",
            &[
                ("Cargo.toml", "[workspace]\nmembers=['a','b','c']\n"),
                ("a/Cargo.toml", MANIFEST),
                // A source module named `target` (no manifest beside it).
                ("a/src/lib.rs", "mod target;\n"),
                (
                    "a/src/target/mod.rs",
                    "#[path = \"../../../b/src/x.rs\"]\nmod x;\n",
                ),
                (
                    "c/Cargo.toml",
                    "[package]\nname='c'\nversion='0.1.0'\nedition='2021'\n[[test]]\nname='helper'\npath='../b/src/helper.rs'\n",
                ),
                ("c/src/lib.rs", ""),
                ("b/Cargo.toml", MANIFEST),
                ("b/src/lib.rs", ""),
                ("b/src/x.rs", ""),
                ("b/src/helper.rs", ""),
                ("b/src/stray.rs", ""),
            ],
        )?;
        let context = evidence_for(&root, &["b/src/x.rs", "b/src/helper.rs", "b/src/stray.rs"]);
        assert_eq!(
            context.module_graph_orphans,
            BTreeSet::from([PathBuf::from("b/src/stray.rs")])
        );
        // `include!` pastes text into the including module, so a `mod`
        // declared by the included file resolves against the includer.
        std::fs::write(root.join("b/src/lib.rs"), "include!(\"../gen/frag.rs\");\n")
            .map_err(|error| error.to_string())?;
        std::fs::create_dir_all(root.join("b/gen")).map_err(|error| error.to_string())?;
        std::fs::write(root.join("b/gen/frag.rs"), "mod stray;\n")
            .map_err(|error| error.to_string())?;
        let context = evidence_for(&root, &["b/src/stray.rs"]);
        assert!(
            context.module_graph_orphans.is_empty(),
            "{:?}",
            context.module_graph_orphans
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[cfg(unix)]
    #[test]
    fn walk_matches_modules_reached_through_a_symlinked_directory() -> Result<(), String> {
        // Exact-head review on #4556: `a/src/shared` links to
        // `common/src/shared`, so `a` compiles `common/src/shared/x.rs`
        // under another spelling.
        let root = fixture(
            "symlinked",
            &[
                ("Cargo.toml", "[workspace]\nmembers=['a','common']\n"),
                ("a/Cargo.toml", MANIFEST),
                ("a/src/lib.rs", "mod shared;\n"),
                ("common/Cargo.toml", MANIFEST),
                ("common/src/lib.rs", ""),
                ("common/src/shared/mod.rs", "pub mod x;\n"),
                ("common/src/shared/x.rs", ""),
            ],
        )?;
        let unlinked = evidence_for(&root, &["common/src/shared/x.rs"]);
        assert!(
            unlinked
                .module_graph_orphans
                .contains(Path::new("common/src/shared/x.rs")),
            "fixture control: without the link no target compiles the file"
        );
        std::os::unix::fs::symlink(root.join("common/src/shared"), root.join("a/src/shared"))
            .map_err(|error| error.to_string())?;
        let context = evidence_for(&root, &["common/src/shared/x.rs"]);
        assert!(
            context.module_graph_orphans.is_empty(),
            "{:?}",
            context.module_graph_orphans
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn name_only_target_layouts_are_judged_in_the_committed_view() -> Result<(), String> {
        // #16051 review: a name-only `[[test]]` with both default layouts in
        // the working tree is ambiguous there, but `HEAD` holds only
        // `tests/smoke.rs`, so a committed-history walk keeps that root.
        let root = fixture(
            "committed-layouts",
            &[
                ("Cargo.toml", MANIFEST),
                ("src/lib.rs", ""),
                ("tests/smoke.rs", ""),
                ("tests/smoke/main.rs", ""),
            ],
        )?;
        let entries: toml::Value =
            toml::from_str("test = [{ name = \"smoke\" }]").map_err(|error| error.to_string())?;
        let tests = root.join("tests");
        assert!(
            named_default_roots(&root, entries.get("test"), &tests).is_empty(),
            "both layouts in one snapshot are ambiguous"
        );
        let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
            &root,
            [
                ("tests/smoke.rs", Some(b"".as_slice())),
                ("tests/smoke/main.rs", None),
            ],
        );
        let committed = crate::analysis::committed_source::with_overlay(
            Some(std::sync::Arc::new(overlay)),
            || named_default_roots(&root, entries.get("test"), &tests),
        );
        assert_eq!(
            committed,
            vec![tests.join("smoke.rs")],
            "a worktree-only alternate layout keeps the committed root"
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn escaping_scan_reads_committed_files_missing_from_disk() -> Result<(), String> {
        // Re-review on #4556: at `HEAD`, `a/src/gen.rs` reaches `b`'s
        // undeclared file through `#[path]`; the working tree deleted it.
        let root = fixture(
            "committed-missing",
            &[
                ("Cargo.toml", "[workspace]\nmembers=['a','b']\n"),
                ("a/Cargo.toml", MANIFEST),
                ("a/src/lib.rs", "mod gen;\n"),
                ("b/Cargo.toml", MANIFEST),
                ("b/src/lib.rs", ""),
                ("b/src/reached.rs", ""),
            ],
        )?;
        let worktree = evidence_for(&root, &["b/src/reached.rs"]);
        assert!(
            worktree
                .module_graph_orphans
                .contains(Path::new("b/src/reached.rs")),
            "fixture control: the working tree has no edge to the file"
        );
        let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
            &root,
            [(
                "a/src/gen.rs",
                Some(b"#[path = \"../../b/src/reached.rs\"]\nmod reached;\n".as_slice()),
            )],
        );
        let committed = crate::analysis::committed_source::with_overlay(
            Some(std::sync::Arc::new(overlay)),
            || evidence_for(&root, &["b/src/reached.rs"]),
        );
        assert!(
            committed.module_graph_orphans.is_empty(),
            "{:?}",
            committed.module_graph_orphans
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn declarers_in_skipped_dirs_ancestors_and_head_only_manifests_are_asked() -> Result<(), String>
    {
        // Third review on #4556. `fixtures/x` compiles `b/src/shared.rs`
        // from its `[lib]`; the root package compiles `inner/mod.rs` across
        // `inner/Cargo.toml`. `stray.rs` and `b/src/stray.rs` stay orphans.
        let root = fixture(
            "declarer-shapes",
            &[
                (
                    "Cargo.toml",
                    "[package]\nname='root'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib.rs'\n[workspace]\nmembers=['b','fixtures/x','inner']\n",
                ),
                ("lib.rs", "mod inner;\n"),
                ("stray.rs", ""),
                (
                    "inner/Cargo.toml",
                    "[package]\nname='inner'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='own.rs'\n",
                ),
                ("inner/own.rs", ""),
                ("inner/mod.rs", ""),
                ("b/Cargo.toml", MANIFEST),
                ("b/src/lib.rs", ""),
                ("b/src/shared.rs", ""),
                ("b/src/stray.rs", ""),
                (
                    "fixtures/x/Cargo.toml",
                    "[package]\nname='x'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='../../b/src/shared.rs'\n",
                ),
            ],
        )?;
        let candidates = [
            "inner/mod.rs",
            "stray.rs",
            "b/src/shared.rs",
            "b/src/stray.rs",
        ];
        let context = evidence_for(&root, &candidates);
        assert_eq!(
            context.module_graph_orphans,
            BTreeSet::from([PathBuf::from("b/src/stray.rs"), PathBuf::from("stray.rs")])
        );
        // A manifest that exists only at `HEAD` is invisible to the listing,
        // so no verdict is issued.
        let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
            &root,
            [(
                "c/Cargo.toml",
                Some(b"[package]\nname='c'\nversion='0.1.0'\nedition='2021'\n".as_slice()),
            )],
        );
        let committed = crate::analysis::committed_source::with_overlay(
            Some(std::sync::Arc::new(overlay)),
            || evidence_for(&root, &candidates),
        );
        assert!(
            committed.module_graph_orphans.is_empty(),
            "{:?}",
            committed.module_graph_orphans
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn legacy_project_manifest_is_not_workspace_only() -> Result<(), String> {
        // Delta review on #4556: Cargo still builds `[project]` below
        // edition 2024, so a nested `legacy/Cargo.toml` using it is unknown,
        // not a manifest that compiles nothing.
        let root = fixture(
            "legacy-project",
            &[
                ("Cargo.toml", MANIFEST),
                ("src/lib.rs", ""),
                (
                    "legacy/Cargo.toml",
                    "[project]\nname='legacy'\nversion='0.1.0'\n",
                ),
                ("legacy/src/lib.rs", "mod stray;\n"),
                ("legacy/src/stray.rs", ""),
            ],
        )?;
        let context = evidence_for(&root, &["legacy/src/stray.rs"]);
        assert!(
            context.module_graph_orphans.is_empty(),
            "{:?}",
            context.module_graph_orphans
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn walk_reads_the_committed_manifest_under_the_overlay() -> Result<(), String> {
        // Devin review on #4556: a committed-history run reads `HEAD` source,
        // so the root inventory must come from the `HEAD` manifest too. On
        // disk the lib root moved to `src/new.rs`; at `HEAD` it is
        // `src/old.rs`, which therefore is compiled and must not be an orphan.
        let root = fixture(
            "dirty-manifest",
            &[
                (
                    "Cargo.toml",
                    "[package]\nname='tree'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='src/new.rs'\n",
                ),
                ("src/new.rs", ""),
                ("src/old.rs", ""),
            ],
        )?;
        let worktree = evidence_for(&root, &["src/old.rs"]);
        assert!(
            worktree
                .module_graph_orphans
                .contains(Path::new("src/old.rs")),
            "fixture control: the working-tree manifest leaves `src/old.rs` unreached"
        );
        let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
            &root,
            [
                (
                    "Cargo.toml",
                    Some(
                        b"[package]\nname='tree'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='src/old.rs'\n"
                            .as_slice(),
                    ),
                ),
                ("src/new.rs", None),
            ],
        );
        let committed = crate::analysis::committed_source::with_overlay(
            Some(std::sync::Arc::new(overlay)),
            || evidence_for(&root, &["src/old.rs"]),
        );
        assert!(
            committed.module_graph_orphans.is_empty(),
            "the `HEAD` manifest compiles `src/old.rs`: {:?}",
            committed.module_graph_orphans
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn read_ahead_scans_module_files_under_the_overlay() -> Result<(), String> {
        // Module files are read ahead on the rayon workers, which must see
        // the committed-source overlay the calling thread installed. On disk
        // the lib root declares nothing; at `HEAD` it declares `mod old;`.
        let root = fixture(
            "dirty-module",
            &[
                ("Cargo.toml", MANIFEST),
                ("src/lib.rs", ""),
                ("src/old.rs", ""),
            ],
        )?;
        let worktree = evidence_for(&root, &["src/old.rs"]);
        assert!(
            worktree
                .module_graph_orphans
                .contains(Path::new("src/old.rs")),
            "fixture control: the working-tree root leaves `src/old.rs` unreached"
        );
        let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
            &root,
            [("src/lib.rs", Some(b"mod old;\n".as_slice()))],
        );
        let committed = crate::analysis::committed_source::with_overlay(
            Some(std::sync::Arc::new(overlay)),
            || evidence_for(&root, &["src/old.rs"]),
        );
        assert!(
            committed.module_graph_orphans.is_empty(),
            "the `HEAD` root declares `src/old.rs`: {:?}",
            committed.module_graph_orphans
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn unresolved_path_routes_name_the_declaration_for_files_only_it_reaches() -> Result<(), String>
    {
        let root = fixture(
            "unresolved-routes",
            &[
                ("Cargo.toml", MANIFEST),
                (
                    "src/lib.rs",
                    "pub mod reached;\n\
                     #[cfg_attr(unix, path = \"platform/unix_impl.rs\")]\n\
                     mod sys;\n\
                     #[path = concat!(\"dyn\", \"amic.rs\")]\n\
                     mod dynamic;\n\
                     #[cfg_attr(unix, path = \"a_impl.rs\")] mod a; \
                     #[cfg_attr(unix, path = \"b_impl.rs\")] mod b;\n",
                ),
                ("src/reached.rs", ""),
                ("src/platform/unix_impl.rs", "mod inner;\n"),
                ("src/platform/inner.rs", ""),
                // A `#[path]` file is a directory owner: `mod inner;` never
                // loads its stem-directory twin (#15877).
                ("src/platform/unix_impl/inner.rs", ""),
                // Default resolution when the `cfg_attr` does not apply.
                ("src/sys.rs", ""),
                // A plain `#[path]` always applies, so `mod dynamic;` never
                // loads `dynamic.rs`.
                ("src/dynamic.rs", ""),
                ("src/stray.rs", ""),
                // Two declarations on one line are two routes.
                ("src/a_impl.rs", ""),
                ("src/b_impl.rs", ""),
            ],
        )?;
        let context = evidence_for(
            &root,
            &[
                "src/platform/unix_impl.rs",
                "src/platform/inner.rs",
                "src/platform/unix_impl/inner.rs",
                "src/sys.rs",
                "src/reached.rs",
                "src/dynamic.rs",
                "src/stray.rs",
                "src/b_impl.rs",
            ],
        );
        let declaration = (PathBuf::from("src/lib.rs"), 3);
        assert_eq!(
            context.module_graph_unresolved_routes,
            BTreeMap::from([
                (PathBuf::from("src/platform/inner.rs"), declaration.clone()),
                (
                    PathBuf::from("src/platform/unix_impl.rs"),
                    declaration.clone()
                ),
                (PathBuf::from("src/sys.rs"), declaration),
                (
                    PathBuf::from("src/b_impl.rs"),
                    (PathBuf::from("src/lib.rs"), 6)
                ),
            ]),
            "only the spelled target, its child and the default resolution are routes"
        );
        // The unresolved declarations keep every verdict unknown.
        assert!(
            context.module_graph_orphans.is_empty(),
            "{:?}",
            context.module_graph_orphans
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn unresolved_route_yields_to_a_resolved_path_from_another_package() -> Result<(), String> {
        // Package `b` compiles `a/src/x.rs` through a resolved `#[path]`, so
        // the file has a context even though `a` only names it in a
        // `cfg_attr`. `a/src/y.rs` has no such route and stays named.
        let root = fixture(
            "unresolved-routes-sibling",
            &[
                (
                    "Cargo.toml",
                    "[workspace]\nmembers = ['a', 'b']\nresolver = '2'\n",
                ),
                (
                    "a/Cargo.toml",
                    "[package]\nname='a'\nversion='0.1.0'\nedition='2021'\n",
                ),
                (
                    "a/src/lib.rs",
                    "#[cfg_attr(windows, path = \"x.rs\")]\nmod sys;\n\
                     #[cfg_attr(windows, path = \"y.rs\")]\nmod other;\n",
                ),
                ("a/src/x.rs", ""),
                ("a/src/y.rs", ""),
                (
                    "b/Cargo.toml",
                    "[package]\nname='b'\nversion='0.1.0'\nedition='2021'\n",
                ),
                (
                    "b/src/lib.rs",
                    "#[path = \"../../a/src/x.rs\"]\npub mod x;\n",
                ),
            ],
        )?;
        let context = evidence_for(&root, &["a/src/x.rs", "a/src/y.rs"]);
        assert_eq!(
            context.module_graph_unresolved_routes,
            BTreeMap::from([(
                PathBuf::from("a/src/y.rs"),
                (PathBuf::from("a/src/lib.rs"), 4)
            )]),
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    const WIDE_PRODUCTION_MODULES: usize = 24;

    fn wide_package_files(extra: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut files = vec![
            ("Cargo.toml".to_owned(), MANIFEST.to_owned()),
            ("tests/it.rs".to_owned(), String::new()),
            ("benches/hot.rs".to_owned(), String::new()),
            ("examples/demo.rs".to_owned(), String::new()),
            ("src/orphan.rs".to_owned(), String::new()),
        ];
        let mut lib = String::new();
        for index in 0..WIDE_PRODUCTION_MODULES {
            lib.push_str(&format!("mod m{index:02};\n"));
            files.push((format!("src/m{index:02}.rs"), String::new()));
        }
        files.push(("src/lib.rs".to_owned(), lib));
        for (path, text) in extra {
            files.push(((*path).to_owned(), (*text).to_owned()));
        }
        files
    }

    fn wide_package_refs(files: &[(String, String)]) -> Vec<(&str, &str)> {
        files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect()
    }

    fn module_graph_verdict_bytes(context: &SourceRoleContext) -> String {
        format!(
            "{:?}\n{:?}\n{:?}",
            context.module_graph_orphans,
            context.declared_production_sources,
            context.module_graph_unresolved_routes
        )
    }

    #[test]
    fn evidence_target_does_not_scan_the_production_module_tree() -> Result<(), String> {
        let files = wide_package_files(&[]);
        let root = fixture("evidence-first-scans", &wide_package_refs(&files))?;
        let package = lexical(&normalize(&root));
        let path = |relative: &str| lexical(&normalize(&root.join(relative)));
        let mut walk = PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        assert_eq!(
            walk.find(&root, &[path("tests/it.rs")]),
            Some(Origin::Evidence)
        );
        let scanned = walk.scans.len() + walk.read_ahead.len();
        assert!(
            scanned < 6,
            "a tests/*.rs hit must not expand ~{WIDE_PRODUCTION_MODULES} production modules: {scanned} scans"
        );
        assert!(
            !walk.scans.contains_key(&path("src/lib.rs")),
            "production root must stay unexpanded after an evidence-only hit"
        );

        let mut benches = PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        assert_eq!(
            benches.find(&root, &[path("benches/hot.rs")]),
            Some(Origin::Evidence)
        );
        let scanned = benches.scans.len() + benches.read_ahead.len();
        assert!(
            scanned < 6,
            "a benches/*.rs hit must not expand the production tree: {scanned} scans"
        );

        let mut examples = PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        assert_eq!(
            examples.find(&root, &[path("examples/demo.rs")]),
            Some(Origin::Evidence)
        );
        let scanned = examples.scans.len() + examples.read_ahead.len();
        assert!(
            scanned < 6,
            "an examples/*.rs hit must not expand the production tree: {scanned} scans"
        );

        let mut production = PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        assert_eq!(
            production.find(&root, &[path("src/m00.rs")]),
            Some(Origin::Production)
        );
        assert!(
            production.scans.contains_key(&path("src/lib.rs")),
            "a production hit still walks from the crate root"
        );
        assert!(
            !production.scans.contains_key(&path("tests/it.rs")),
            "a production hit must not drain evidence"
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn evidence_first_walk_keeps_orphan_and_origin_verdicts_byte_identical() -> Result<(), String> {
        let files = wide_package_files(&[]);
        let root = fixture("evidence-first-verdicts", &wide_package_refs(&files))?;
        let package = lexical(&normalize(&root));
        let path = |relative: &str| lexical(&normalize(&root.join(relative)));

        let mut production_first =
            PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        assert_eq!(
            production_first.find(&root, &[path("src/missing.rs")]),
            None,
            "exhaust production then evidence so origins are the pre-reorder baseline"
        );
        let mut evidence_first =
            PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        assert_eq!(
            evidence_first.find(&root, &[path("tests/it.rs")]),
            production_first.reached.get(&path("tests/it.rs")).copied()
        );
        assert_eq!(
            evidence_first.find(&root, &[path("src/m00.rs")]),
            production_first.reached.get(&path("src/m00.rs")).copied()
        );
        assert_eq!(
            evidence_first.find(&root, &[path("src/orphan.rs")]),
            production_first
                .reached
                .get(&path("src/orphan.rs"))
                .copied()
        );
        assert_eq!(
            evidence_first.proves_unreached(),
            production_first.proves_unreached()
        );

        let evidence_first_order = evidence_for(
            &root,
            &[
                "tests/it.rs",
                "benches/hot.rs",
                "examples/demo.rs",
                "src/orphan.rs",
                "src/m00.rs",
            ],
        );
        let production_first_order = evidence_for(
            &root,
            &[
                "src/m00.rs",
                "tests/it.rs",
                "benches/hot.rs",
                "examples/demo.rs",
                "src/orphan.rs",
            ],
        );
        assert_eq!(
            module_graph_verdict_bytes(&evidence_first_order),
            module_graph_verdict_bytes(&production_first_order)
        );
        assert_eq!(
            evidence_first_order.module_graph_orphans,
            BTreeSet::from([PathBuf::from("src/orphan.rs")])
        );
        assert!(
            !evidence_first_order
                .module_graph_orphans
                .contains(Path::new("tests/it.rs"))
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn evidence_path_escape_falls_back_to_the_production_walk() -> Result<(), String> {
        let files = wide_package_files(&[
            (
                "tests/it.rs",
                "#[path = \"../src/m00.rs\"]\nmod m00;\n#[path = \"support/helper.rs\"]\nmod helper;\n",
            ),
            ("tests/support/helper.rs", "mod child;\n"),
            ("tests/support/child.rs", ""),
        ]);
        let root = fixture("evidence-first-escape", &wide_package_refs(&files))?;
        let package = lexical(&normalize(&root));
        let path = |relative: &str| lexical(&normalize(&root.join(relative)));
        let mut walk = PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        assert_eq!(
            walk.find(&root, &[path("tests/it.rs")]),
            Some(Origin::Evidence)
        );
        assert!(
            walk.scans.contains_key(&path("src/lib.rs")),
            "a #[path] in the evidence tree must fall back to production"
        );
        assert_eq!(
            walk.reached.get(&path("src/m00.rs")).copied(),
            Some(Origin::Production),
            "production must win when both phases reach the file"
        );

        let mut baseline = PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        assert_eq!(baseline.find(&root, &[path("src/missing.rs")]), None);
        assert_eq!(
            walk.reached.get(&path("tests/it.rs")).copied(),
            baseline.reached.get(&path("tests/it.rs")).copied()
        );
        assert_eq!(
            walk.reached.get(&path("src/m00.rs")).copied(),
            baseline.reached.get(&path("src/m00.rs")).copied()
        );
        let mut leftover = PackageWalk::new(&root, &package).ok_or("fixture has no package")?;
        assert_eq!(
            leftover.find(&root, &[path("tests/it.rs")]),
            Some(Origin::Evidence)
        );
        assert_eq!(
            leftover.find(&root, &[path("tests/support/child.rs")]),
            Some(Origin::Evidence),
            "fallback must keep the #[path] child's directory anchor"
        );
        assert_eq!(
            leftover
                .reached
                .get(&path("tests/support/child.rs"))
                .copied(),
            baseline
                .reached
                .get(&path("tests/support/child.rs"))
                .copied()
        );

        let evidence_first_order = evidence_for(
            &root,
            &[
                "tests/it.rs",
                "tests/support/child.rs",
                "src/orphan.rs",
                "src/m00.rs",
            ],
        );
        let production_first_order = evidence_for(
            &root,
            &[
                "src/m00.rs",
                "tests/it.rs",
                "tests/support/child.rs",
                "src/orphan.rs",
            ],
        );
        assert_eq!(
            module_graph_verdict_bytes(&evidence_first_order),
            module_graph_verdict_bytes(&production_first_order)
        );
        assert_eq!(
            evidence_first_order.module_graph_orphans,
            BTreeSet::from([PathBuf::from("src/orphan.rs")])
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())
    }

    #[test]
    fn ambiguous_name_only_test_dual_layout_is_not_an_evidence_root() -> Result<(), String> {
        let manifest = "[package]\nname='tree'\nversion='0.1.0'\nedition='2021'\nautotests=false\n\n[[test]]\nname='registered'\n";
        let root = fixture(
            "dual-layout-test",
            &[
                ("Cargo.toml", manifest),
                ("src/lib.rs", "pub fn f() {}\n"),
                ("tests/registered.rs", "#[test] fn from_file() {}\n"),
                ("tests/registered/main.rs", "#[test] fn from_dir() {}\n"),
            ],
        )?;
        let context = evidence_for(&root, &["tests/registered.rs", "tests/registered/main.rs"]);
        assert!(
            context
                .module_graph_orphans
                .contains(Path::new("tests/registered.rs")),
            "ambiguous file layout must not be rooted: {:?}",
            context.module_graph_orphans
        );
        assert!(
            context
                .module_graph_orphans
                .contains(Path::new("tests/registered/main.rs")),
            "ambiguous directory layout must not be rooted: {:?}",
            context.module_graph_orphans
        );

        let sole_file = fixture(
            "dual-layout-file-only",
            &[
                ("Cargo.toml", manifest),
                ("src/lib.rs", ""),
                ("tests/registered.rs", "#[test] fn from_file() {}\n"),
            ],
        )?;
        let reached = evidence_for(&sole_file, &["tests/registered.rs"]);
        assert!(
            !reached
                .module_graph_orphans
                .contains(Path::new("tests/registered.rs")),
            "the sole file layout stays a declared root: {:?}",
            reached.module_graph_orphans
        );
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        std::fs::remove_dir_all(sole_file).map_err(|error| error.to_string())
    }
}
