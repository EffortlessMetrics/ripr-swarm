//! Contextual source-role composition across include and module edges (#3533).
//!
//! Per-file parsing classifies each function from its own file's syntax only.
//! Rust compilation crosses those boundaries: an out-of-line
//! `#[cfg(test)] mod tests;` makes every function in the child file
//! test-only, and a file-level `include!` pastes a fragment into the
//! including file's context. Before this pass, roles never crossed those
//! edges — ripr's own out-of-line test-module helpers classified as
//! `Production` and re-entered the production seam inventory.
//!
//! This pass runs **after** the style normalizer (which recomputes roles from
//! same-file text and would stomp any earlier composition) and composes roles
//! per occurrence under one closed rule:
//!
//! - **Evidence roles union; production requires both sides production.** A
//!   function already carrying an evidence role keeps it. A `Production`
//!   function inside a context that structurally requires a test build is
//!   granted `CfgTestModule`.
//! - **Composition only mints `CfgTestModule`** (evidence-only). It never
//!   creates executable `TestFact`s — that stays behind the #3499/#3532
//!   executable-test authority. The one removal is the tests of a file no
//!   Cargo target compiles (#8999), which never run.
//! - **Unknown fails closed.** Ambiguous or cyclic module ownership,
//!   conflicting module/include contexts, dynamic `#[path]` targets, and
//!   unresolved targets grant nothing and name the earliest unresolved edge
//!   on the file's `SourceRoleProvenance`.
//! - **Dual contextual ownership** (one physical file both declared as a
//!   module and included as a fragment) composes only when both contexts
//!   agree; disagreement fails closed. The two-occurrence identity the issue
//!   prefers is not built here; the composed single-identity result stays
//!   conservative in the meantime.

mod module_reach;

use super::FunctionSourceRole;
use super::invisible_owners::InvisibleOwners;
use super::model::{
    ModuleDeclarationFact, ModulePathTarget, ResolvedIncludeParent, RustIndex,
    SourceRoleProvenance, TestFact,
};
use super::stray_files;
use super::{SourceRoleProvenanceEdge, SourceRoleProvenanceEdgeKind};
use crate::analysis::committed_source::{committed_bytes_at, is_file_at};
#[cfg(test)]
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

/// Chain-walk bound, mirroring the include pass's depth limit. Module and
/// include chains past this bound are exotic input that fails closed instead
/// of risking unbounded recursion.
pub(super) const MAX_CONTEXT_CHAIN_DEPTH: usize = 32;

/// Limitation reason: two distinct parent declarations resolve to the same
/// child file (or a default-resolution declaration matches both candidate
/// layouts), so no single contextual role can be composed.
pub(super) const REASON_MODULE_AMBIGUOUS_PARENT: &str = "rust_module_ambiguous_parent";
/// Limitation reason: the module/include context chain cycled or exceeded the
/// depth bound, so the context could not be resolved.
pub(super) const REASON_MODULE_CYCLE_OR_DEPTH_LIMIT: &str = "rust_module_cycle_or_depth_limit";
/// Limitation reason: the file is both a module child and an include fragment
/// and the two contexts disagree on test requirement.
pub(super) const REASON_MODULE_CONTEXT_CONFLICT: &str = "rust_module_context_conflict";

/// One resolved module-declaration edge: parent file declares an out-of-line
/// module whose child file exists in the index.
#[derive(Clone)]
struct ModuleEdge {
    parent: PathBuf,
    declaration: String,
    line: usize,
    requires_test: bool,
    /// The declaration's only cfg guard is exactly `#[cfg(kani)]` (#13736):
    /// the child exists only in a Kani verification build.
    cfg_kani: bool,
    /// The parent declared the child outside the item tree (#19920).
    block_level: bool,
}

/// One indexed declaring owner keyed while resolving ambiguous module parents.
type ModuleDeclarationOwner = (PathBuf, usize, String, bool, bool);
type ModuleDeclarationOwnerCandidates = BTreeMap<PathBuf, BTreeSet<ModuleDeclarationOwner>>;

/// The effective test requirement of a file's composition context.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Context {
    /// Every recorded context edge resolved and none requires a test build.
    Production,
    /// At least one recorded context edge structurally requires a test build.
    RequiresTest,
    /// A context edge could not be resolved; the named reason is the earliest
    /// unresolved edge in the chain.
    Unresolved(&'static str),
}

impl Context {
    /// `Some(true)` when the context structurally requires a test build,
    /// `Some(false)` when it provably does not, `None` when unresolved.
    fn requires_test(&self) -> Option<bool> {
        match self {
            Context::RequiresTest => Some(true),
            Context::Production => Some(false),
            Context::Unresolved(_) => None,
        }
    }

    fn unresolved_reason(&self) -> Option<String> {
        match self {
            Context::Unresolved(reason) => Some((*reason).to_string()),
            _ => None,
        }
    }
}

/// Composes contextual source roles across the include and module edges of a
/// fully parsed, normalized index. Deterministic: all intermediate maps are
/// ordered, so grants and provenance are byte-identical across runs.
pub(super) fn compose_index_source_roles(index: &mut RustIndex, workspace_root: &Path) {
    index.workspace_root = Some(workspace_root.to_path_buf());
    index.relative_imports_memo = Default::default();
    let mut execution_parents = BTreeMap::new();
    let mut unresolved_declaration = false;
    let module_edges = resolved_module_edges(
        index,
        workspace_root,
        &mut execution_parents,
        &mut unresolved_declaration,
    );
    index.execution_module_parents = Some(execution_parents);
    index.unresolved_module_declaration = unresolved_declaration;
    // #20044 row 3: keep each unindexed fragment's text on the index. Its
    // namings are its includer's, so the unseen-reach scan can tell that a
    // function the fragment calls (through a nested block-level `#[path]`)
    // may be reached, exactly as if the fragment were written in the
    // includer.
    //
    // These texts are the one reading of such a fragment: the owner pin's
    // include reach asks them instead of opening the file (#21828).
    let mut fragment_sources = BTreeMap::new();
    let mut refused_at_head = false;
    for fragment in fragments_outside_the_index(index) {
        match read_fragment(workspace_root, &fragment) {
            Ok(Some(source)) => {
                fragment_sources.insert(fragment, source);
            }
            Ok(None) => {}
            Err(RefusedAtHead) => refused_at_head = true,
        }
    }
    index.unindexed_fragment_sources = fragment_sources;
    index.include_fragment_refused_at_head = refused_at_head;
    let (external_docs_read, external_docs) = readable_external_docs(index, workspace_root);
    index.external_docs_read = external_docs_read;
    index.unindexed_fragment_sources.extend(external_docs);
    // Phase 1 (immutable): resolve every file's context and provenance.
    // The resolver borrows `include_parents`, so all mutations wait for it
    // to go out of scope.
    let cfg_kani_files: BTreeSet<PathBuf>;
    let resolutions: Vec<(PathBuf, Context, SourceRoleProvenance)> = {
        let mut resolver = ContextResolver {
            module_edges,
            include_parents: &index.include_parents,
            memo: BTreeMap::new(),
            kani_memo: BTreeMap::new(),
            invisible_owners: InvisibleOwners::new(index, workspace_root),
        };
        let resolutions = index
            .files
            .keys()
            .cloned()
            .map(|file| {
                let (context, provenance) = resolver.context_with_provenance(&file);
                (file, context, provenance)
            })
            .collect::<Vec<_>>();
        cfg_kani_files = index
            .files
            .keys()
            .filter(|file| resolver.cfg_kani_only(file, 0))
            .cloned()
            .collect::<BTreeSet<_>>();
        resolutions
    };
    index.cfg_kani_module_files = cfg_kani_files;

    let outside_module_tree = files_outside_module_tree(index, workspace_root, &resolutions);

    // Phase 2 (mutable): record provenance and grant evidence roles.
    let mut granted: BTreeSet<PathBuf> = BTreeSet::new();
    for (file, context, mut provenance) in resolutions {
        if context == Context::RequiresTest {
            granted.insert(file.clone());
        }
        provenance.outside_module_tree = outside_module_tree.contains(&file);
        let has_provenance = !provenance.edges.is_empty()
            || provenance.earliest_unresolved_reason.is_some()
            || provenance.outside_module_tree;
        if has_provenance && let Some(facts) = index.files.get_mut(&file) {
            facts.role_provenance = provenance;
        } else if let Some(facts) = index.files.get_mut(&file) {
            // Incremental reuse keeps earlier file facts: a verdict the
            // latest pass no longer reaches must not linger.
            facts.role_provenance.outside_module_tree = false;
        }
    }
    withhold_tests_outside_module_tree(index, &outside_module_tree);
    let skipped_unit_tests = files_in_skipped_unit_test_targets(index, workspace_root);
    withhold_tests_outside_module_tree(index, &skipped_unit_tests);
    index.cargo_test_skipped_files = skipped_unit_tests;
    if granted.is_empty() {
        return;
    }
    apply_cfg_test_module_grants(index, &granted);
}

/// Drops the executable tests of files that no Cargo target compiles (#8999):
/// they never run, so they are not related-test evidence. Only the test
/// registrations go; the files, their functions and their provenance stay, so
/// an owner in such a file still reads as outside the module tree. Every
/// composition pass starts from freshly normalized tests. Same-run index
/// extension refuses a merge that links a file the core withheld here when
/// that revived file has tests, and falls back to a fresh build (#12947): the
/// revived tests would be rebuilt from function facts rather than the parser's
/// test facts. A revived file without tests extends.
fn withhold_tests_outside_module_tree(index: &mut RustIndex, outside: &BTreeSet<PathBuf>) {
    if outside.is_empty() {
        return;
    }
    for file in outside {
        if let Some(facts) = index.files.get_mut(file) {
            facts.tests.clear();
        }
    }
    let test_facts = &index.test_facts;
    index
        .test_order
        .retain(|&id| !outside.contains(&test_facts[id].file));
}

/// Drops, from a built index, the tests a default `cargo test` does not run
/// (#6979): those of the `unreached` files, except the trybuild pass files'
/// registered `main` tests, which run when a runner selecting them does. A
/// registered test whose every runner is unreached is dropped too. `keep`
/// keeps all its tests when none of them would survive, so the caller can
/// refuse the file by name; the result says whether that happened.
pub(in crate::analysis) fn withhold_unrun_tests(
    index: &mut RustIndex,
    unreached: &BTreeSet<PathBuf>,
    keep: Option<&Path>,
) -> bool {
    // Whether the file is a registered pass file and some runner of it runs.
    let live_runner = |file: &Path| {
        index
            .trybuild_pass_runners
            .get(file)
            .map(|runners| runners.iter().any(|runner| !unreached.contains(runner)))
    };
    let is_unrun = |test: &TestFact| match live_runner(&test.file) {
        Some(live) if test.name == super::trybuild_pass::SYNTHETIC_PASS_TEST_NAME => !live,
        _ => unreached.contains(&test.file),
    };
    let keep = keep.map(crate::analysis::workspace::normalize_path);
    let is_kept = |file: &Path| Some(crate::analysis::workspace::normalize_path(file)) == keep;
    // A pass file can also be a compiled module with tests of its own, which
    // survive a dead runner, so ask each of the file's tests.
    let refused = index
        .files
        .iter()
        .find(|(file, _)| is_kept(file))
        .is_some_and(|(_, facts)| {
            !facts.tests.is_empty()
                && facts
                    .tests
                    .iter()
                    .all(|&id| is_unrun(&index.test_facts[id]))
        });
    let dropped = index
        .test_order
        .iter()
        .copied()
        .filter(|&id| {
            let test = &index.test_facts[id];
            !(refused && is_kept(&test.file)) && is_unrun(test)
        })
        .collect::<BTreeSet<_>>();
    if !dropped.is_empty() {
        for facts in index.files.values_mut() {
            facts.tests.retain(|id| !dropped.contains(id));
        }
        index.test_order.retain(|id| !dropped.contains(id));
    }
    refused
}

/// The test-holding files whose every execution root is a crate root that
/// `cargo test` does not build as a libtest binary (#14962): `[lib] test =
/// false`, `[[bin]] test = false`, or a bin's unmet default-feature
/// `required-features`, as cargo metadata reports them through
/// [`ManifestInventory`]. #14972 adds an example with metadata `test =
/// false` (the default), and a conventional root (`src/main.rs`,
/// `src/lib.rs`, ...) that cargo did not discover as any target because the
/// package turns an `auto*` key off. The `#[test]` functions such a module tree
/// compiles print `running 0 tests`, so they are not discriminators.
/// Doctests are a separate rustdoc run (`[lib] doctest`) and register after
/// this pass, so they keep their credit. A skipped `[[test]]` target keeps
/// its existing owners (#7265 harness verdict, #8016 file drop).
///
/// Fail closed toward credit. A file whose module ancestry is unknown
/// (include edge, lexical fallback, unresolved or cyclic edge) keeps its
/// tests; so does a file reached from any root cargo runs, a root cargo
/// metadata does not list (unless the package turns auto-discovery off) or
/// cannot report, a root an example with `test = true` owns, and any root a
/// `bench` or build-script target owns. The metadata probe runs only when an
/// execution root's package manifest spells `test = false` on its `[lib]`
/// or a `[[bin]]` table, a bin names `required-features`, an `[[example]]`
/// table or a false `auto*` key exists, or the root sits under the
/// package's `examples/` directory (#14972). In a committed-history check
/// the probe answers for `HEAD`, or is unavailable (#21936).
///
/// The index is only part of the workspace: a draft or instant run indexes
/// less, and a build-script `include!` never enters it. So a skip also needs
/// [`WorkspaceMountScan`] over every workspace source on disk: no source
/// outside the file's own skipped ancestry may spell its file name or
/// declare a `mod` of its stem that could reach it, no source may build a `mod`/`include!`
/// operand dynamically, and cargo metadata may list the file as no live or
/// unmodeled target (#14962 review). The scan asks about every ancestry
/// member except a lib or bin root metadata lists as skipped: an
/// undiscovered root and a skipped example or bench root are asked too
/// (#14972 review, #15262). The verdict then does not depend on how much of the workspace
/// the run indexed. A holder whose own package
/// manifest switches nothing off is never asked, even when `#[path]` places
/// it under another package's skipped root (it keeps its credit).
///
/// Cost: one `cargo metadata --no-deps --offline` probe per composition pass
/// that has a premise (a check builds up to two indexes), plus one walk of
/// the workspace sources once a candidate passes the metadata checks.
fn files_in_skipped_unit_test_targets(
    index: &RustIndex,
    workspace_root: &Path,
) -> BTreeSet<PathBuf> {
    let mut skipped = BTreeSet::new();
    let holders: Vec<&PathBuf> = index
        .files
        .iter()
        .filter(|(_, facts)| !facts.tests.is_empty() && !facts.role_provenance.outside_module_tree)
        .map(|(file, _)| file)
        .collect();
    if holders.is_empty() {
        return skipped;
    }
    let mut crate_roots = CrateRoots::default();
    let mut premises: BTreeMap<PathBuf, SkipPremise> = BTreeMap::new();
    let mut premise_of =
        |crate_roots: &mut CrateRoots, path: &Path| -> Option<(PathBuf, SkipPremise)> {
            let package_dir = crate_roots.package_manifest_dir(workspace_root, path)?;
            let premise = *premises
                .entry(package_dir.clone())
                .or_insert_with(|| manifest_skip_premise(workspace_root, &package_dir));
            // #14972: an `examples/` source is a default `test = false` target
            // whatever the manifest says, and so is a `benches/` source
            // (#15262).
            let in_default_skipped_dir = path.strip_prefix(&package_dir).is_ok_and(|relative| {
                relative.starts_with("examples") || relative.starts_with("benches")
            });
            Some((
                package_dir,
                SkipPremise {
                    probe: premise.probe || in_default_skipped_dir,
                    ..premise
                },
            ))
        };
    let mut inventory = crate::analysis::workspace::ManifestInventory::default();
    let mut verdicts: BTreeMap<PathBuf, bool> = BTreeMap::new();
    // Skipped roots the mount scan still asks about like any other ancestry
    // member (#14972): a root cargo did not discover (metadata pins no
    // target to it) and a skipped example or bench root, since a running
    // target can mount one through `include!` inside a module body, an edge
    // the index does not record (#14972 review, #15262). Lib and bin `test = false`
    // roots stay exempt (#14962).
    let mut scanned_roots: BTreeSet<PathBuf> = BTreeSet::new();
    let mut mounts: Option<Option<WorkspaceMountScan>> = None;
    for file in holders {
        // The cheap manifest premise first: a holder whose own package
        // switches no target off skips no ancestry walk.
        let holder_premise =
            premise_of(&mut crate_roots, file).is_some_and(|(_, premise)| premise.probe);
        if !holder_premise {
            continue;
        }
        let Some(context) = index.execution_context(file) else {
            continue;
        };
        if context.roots.is_empty() {
            continue;
        }
        // With no workspace membership the analyzed package cannot run its
        // bench targets. Keep other execution roots on their ordinary path.
        if context.roots.iter().all(|root| root.starts_with("benches"))
            && inventory.workspace_membership_rejected(workspace_root)
        {
            skipped.insert(file.clone());
            continue;
        }
        let all_skipped = context.roots.iter().all(|root| {
            if let Some(verdict) = verdicts.get(root) {
                return *verdict;
            }
            let verdict =
                premise_of(&mut crate_roots, root).is_some_and(|(package_dir, premise)| {
                    if !premise.probe {
                        return false;
                    }
                    if inventory.crate_root_unit_tests_skipped(workspace_root, root) {
                        if inventory.crate_root_skipped_example_or_bench(workspace_root, root) {
                            scanned_roots.insert(root.clone());
                        }
                        return true;
                    }
                    let unlisted = premise.undiscovered_roots
                        && inventory.crate_root_undiscovered(workspace_root, root, &package_dir);
                    if unlisted {
                        scanned_roots.insert(root.clone());
                    }
                    unlisted
                });
            verdicts.insert(root.clone(), verdict);
            verdict
        });
        if !all_skipped {
            continue;
        }
        // #14962 review: the index is a subset of the workspace (a draft or
        // instant run indexes less, and a generated `include!` never enters
        // it), so a running target may mount the file where no indexed edge
        // shows it. Every workspace source on disk is asked instead.
        let scan = mounts.get_or_insert_with(|| {
            inventory
                .workspace_package_dirs(workspace_root)
                .and_then(|package_dirs| WorkspaceMountScan::read(workspace_root, &package_dirs))
        });
        let Some(scan) = scan.as_ref() else {
            return BTreeSet::new();
        };
        let mut chain: BTreeSet<&Path> = context.roots.iter().map(PathBuf::as_path).collect();
        for edge in &context.edges {
            chain.insert(&edge.parent);
            chain.insert(&edge.child);
        }
        chain.insert(file);
        // Every file of the ancestry, not only the holder: an intermediate
        // module that is itself a running target root (`[[test]] path =
        // "src/container.rs"`) or that another source mounts compiles the
        // holder into a target `cargo test` runs (#14962 review, Devin). A
        // root cargo did not discover is no listed target, and a skipped
        // example or bench is no target another crate builds (#14972,
        // #15262), so a source
        // outside the chain that names either may mount it into a running
        // target where the indexed edges do not show it.
        let ancestry_may_run = chain.iter().any(|member| {
            inventory.crate_root_may_run(workspace_root, member)
                || ((scanned_roots.contains(*member)
                    || !context.roots.iter().any(|root| root == member))
                    && scan.may_mount(member, &chain))
        });
        if !ancestry_may_run && !scan.may_forward_module_outside(&chain) {
            skipped.insert(file.clone());
        }
    }
    skipped
}

pub(super) fn may_build_mount_operands(source: &str) -> bool {
    !matches!(mount_operand_doubt(source), MountOperandDoubt::None)
}

enum MountOperandDoubt {
    None,
    ForwardedModule,
    Unbound,
}

/// Whether `source` may mount a module through a file the scan cannot
/// name or read, judged on Rust tokens so comments, whitespace and string
/// contents cannot hide or fake a mount (#14962 review):
///
/// - a `macro_rules!` or `macro` body holding a `mod`, `include` or
///   attribute-position `path` token, since its expansion can mount any
///   file (`mod /* c */ $n;`); a macro without them, such as `($e:expr) =>
///   { $e * 2 }`, is no doubt;
/// - any `include` token other than a plain metavariable or an `include!`
///   (any delimiter) whose
///   operand is a string literal naming a `.rs` file: a generated
///   `include!(concat!(env!("OUT_DIR"), ..))`, an `include!("gen.inc")` the
///   scan does not read (it reads only `.rs` sources), and an alias such as
///   `use std::include as inc;` whose `inc!` no rule could follow;
/// - a `path` attribute whose value is a metavariable or a string literal
///   that does not name a `.rs` file (`#[path = "m.txt"]`);
/// - `mod $name` anywhere or a literal `mod` inside a macro invocation's
///   token tree, where the macro may forward it into a declaration.
fn mount_operand_doubt(source: &str) -> MountOperandDoubt {
    let tokens = mount_tokens(source);
    let ident = |at: usize, name: &str| matches!(tokens.get(at), Some(MountToken::Ident(word)) if word == name);
    let punct = |at: usize, mark: char| matches!(tokens.get(at), Some(MountToken::Punct(found)) if *found == mark);
    let is_metavariable = |at: usize| at.checked_sub(1).is_some_and(|prev| punct(prev, '$'));
    // A literal with an escape (`"\u{73}hared.rs"`) decodes to a name the
    // substring scan cannot match, so it names no source the scan can tie
    // back (#14962 review, Devin).
    let names_rust_source = |at: usize| {
        matches!(tokens.get(at), Some(MountToken::Str(text))
            if text.ends_with(".rs") && !text.contains('\\'))
    };
    let mut invocation_depth = 0usize;
    let mut doubt = MountOperandDoubt::None;
    for at in 0..tokens.len() {
        match tokens[at] {
            MountToken::Punct('(' | '[' | '{')
                if invocation_depth > 0
                    || (at >= 2
                        && punct(at - 1, '!')
                        && matches!(tokens[at - 2], MountToken::Ident(_))) =>
            {
                invocation_depth += 1;
            }
            MountToken::Punct(')' | ']' | '}') => {
                invocation_depth = invocation_depth.saturating_sub(1);
            }
            _ => {}
        }
        if ident(at, "macro_rules") && punct(at + 1, '!') {
            if macro_body_may_mount(&tokens, at + 2, true) {
                return MountOperandDoubt::Unbound;
            }
        } else if ident(at, "macro")
            && matches!(tokens.get(at + 1), Some(MountToken::Ident(_)))
            && macro_body_may_mount(&tokens, at + 2, false)
        {
            return MountOperandDoubt::Unbound;
        }
        if ident(at, "include")
            && (!is_metavariable(at) || punct(at + 1, '!'))
            && !(punct(at + 1, '!')
                && (punct(at + 2, '(') || punct(at + 2, '{') || punct(at + 2, '['))
                && names_rust_source(at + 3))
        {
            return MountOperandDoubt::Unbound;
        }
        if ident(at, "path")
            && punct(at + 1, '=')
            && (punct(at + 2, '$')
                || (at > 0
                    && (punct(at - 1, '[') || punct(at - 1, ','))
                    && matches!(tokens.get(at + 2), Some(MountToken::Str(_)))
                    && !names_rust_source(at + 2)))
        {
            return MountOperandDoubt::Unbound;
        }
        if ident(at, "mod") {
            if punct(at + 1, '$') {
                return MountOperandDoubt::Unbound;
            }
            if invocation_depth > 0 && !is_metavariable(at) {
                doubt = MountOperandDoubt::ForwardedModule;
            }
        }
    }
    doubt
}

/// True when the macro definition whose name or body starts at `from` holds
/// a `mod`, `include` or non-`::` `path` token. A `macro_rules!` body is its
/// first delimited group; a `macro` 2.0 definition runs through its first
/// `{ .. }` group, covering an argument list before it.
fn macro_body_may_mount(tokens: &[MountToken], from: usize, first_group_only: bool) -> bool {
    let mut at = from;
    if matches!(tokens.get(at), Some(MountToken::Ident(_))) {
        at += 1;
    }
    let mut depth = 0usize;
    while let Some(token) = tokens.get(at) {
        match token {
            MountToken::Punct('(' | '[' | '{') => depth += 1,
            MountToken::Punct(close @ (')' | ']' | '}')) => {
                if depth <= 1 && (first_group_only || *close == '}') {
                    return false;
                }
                depth = depth.saturating_sub(1);
            }
            MountToken::Ident(word) if depth > 0 => {
                let in_path = |offset: Option<usize>| {
                    offset.is_some_and(|near| {
                        matches!(tokens.get(near), Some(MountToken::Punct(':')))
                    })
                };
                let metavariable = at > 0 && matches!(tokens[at - 1], MountToken::Punct('$'));
                let mounts = match word.as_str() {
                    "mod" => !metavariable,
                    // A metavariable followed by `!` can expand to a mount.
                    "include" => {
                        !metavariable || matches!(tokens.get(at + 1), Some(MountToken::Punct('!')))
                    }
                    "path" => !in_path(at.checked_sub(1)) && !in_path(Some(at + 1)),
                    _ => false,
                };
                if mounts {
                    return true;
                }
            }
            _ if depth == 0 => return false,
            _ => {}
        }
        at += 1;
    }
    false
}

/// One Rust token as the mount check needs it: comments and whitespace are
/// dropped, and a string literal keeps its raw contents.
#[derive(Debug, PartialEq)]
pub(super) enum MountToken {
    Ident(String),
    Str(String),
    Punct(char),
    Other,
}

/// A small Rust lexer: identifiers, string literals (plain, byte, C and raw
/// with any `#` count), char and byte literals, lifetimes, numbers, nested
/// block comments and line comments. An unterminated literal or comment runs
/// to the end of the text.
pub(super) fn mount_tokens(source: &str) -> Vec<MountToken> {
    let chars: Vec<char> = source.chars().collect();
    let len = chars.len();
    let at_is = |at: usize, mark: char| chars.get(at) == Some(&mark);
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < len {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch == '/' && at_is(i + 1, '/') {
            while i < len && chars[i] != '\n' {
                i += 1;
            }
        } else if ch == '/' && at_is(i + 1, '*') {
            let mut depth = 0usize;
            while i < len {
                if chars[i] == '/' && at_is(i + 1, '*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && at_is(i + 1, '/') {
                    depth = depth.saturating_sub(1);
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else if ch == '"' {
            let (text, next) = quoted_literal(&chars, i + 1);
            tokens.push(MountToken::Str(text));
            i = next;
        } else if ch == '\'' {
            i = char_or_lifetime_end(&chars, i);
            tokens.push(MountToken::Other);
        } else if ch.is_alphabetic() || ch == '_' {
            let start = i;
            while i < len && (crate::analysis::is_name_letter(chars[i]) || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if matches!(word.as_str(), "r" | "br" | "cr")
                && let Some((text, next)) = raw_literal(&chars, i)
            {
                tokens.push(MountToken::Str(text));
                i = next;
            } else if matches!(word.as_str(), "b" | "c") && at_is(i, '"') {
                let (text, next) = quoted_literal(&chars, i + 1);
                tokens.push(MountToken::Str(text));
                i = next;
            } else if word == "b" && at_is(i, '\'') {
                i = char_or_lifetime_end(&chars, i);
                tokens.push(MountToken::Other);
            } else {
                tokens.push(MountToken::Ident(word));
            }
        } else if ch.is_ascii_digit() {
            while i < len && (crate::analysis::is_name_letter(chars[i]) || chars[i] == '_') {
                i += 1;
            }
            tokens.push(MountToken::Other);
        } else {
            tokens.push(MountToken::Punct(ch));
            i += 1;
        }
    }
    tokens
}

/// The contents of a `"`-quoted literal whose body starts at `start`, and
/// the index after its closing quote; an escaped quote does not close it.
fn quoted_literal(chars: &[char], start: usize) -> (String, usize) {
    let mut at = start;
    while at < chars.len() && chars[at] != '"' {
        at += if chars[at] == '\\' { 2 } else { 1 };
    }
    let end = at.min(chars.len());
    (
        chars[start..end].iter().collect(),
        (at + 1).min(chars.len()),
    )
}

/// A raw literal (`r"..."`, `r#"..."#`) whose `#`s or quote start at `at`,
/// or `None` for a raw identifier such as `r#mod`.
fn raw_literal(chars: &[char], at: usize) -> Option<(String, usize)> {
    let mut hashes = 0usize;
    while chars.get(at + hashes) == Some(&'#') {
        hashes += 1;
    }
    let open = at + hashes;
    if chars.get(open) != Some(&'"') {
        return None;
    }
    let start = open + 1;
    let mut end = start;
    while end < chars.len() {
        if chars[end] == '"' && (1..=hashes).all(|offset| chars.get(end + offset) == Some(&'#')) {
            break;
        }
        end += 1;
    }
    let text = chars[start..end.min(chars.len())].iter().collect();
    Some((text, (end + 1 + hashes).min(chars.len())))
}

/// The index after a char literal (`'x'`, `'\''`, `'"'`) or after the quote
/// of a lifetime (`'a`), whose quote is at `at`. A lifetime's name is lexed
/// as an identifier after it.
fn char_or_lifetime_end(chars: &[char], at: usize) -> usize {
    if chars.get(at + 1) == Some(&'\\') {
        let mut end = at + 3;
        while end < chars.len() && chars[end] != '\'' {
            end += 1;
        }
        (end + 1).min(chars.len())
    } else if chars.get(at + 2) == Some(&'\'') {
        at + 3
    } else {
        at + 1
    }
}

/// Upper bound on the entries read below one symlinked directory.
const LINKED_DIR_ENTRY_LIMIT: usize = 1_000;

/// True when the symlinked directory `link` may hold a Rust source: it holds
/// a `.rs` file or another symlink at any depth, or cannot be read within
/// [`LINKED_DIR_ENTRY_LIMIT`] entries (#14962 review n3).
fn linked_dir_may_hold_sources(link: &Path) -> bool {
    let mut pending = vec![link.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return true;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return true;
            };
            seen += 1;
            if seen > LINKED_DIR_ENTRY_LIMIT {
                return true;
            }
            let Ok(kind) = entry.file_type() else {
                return true;
            };
            if kind.is_symlink() || entry.file_name().to_string_lossy().ends_with(".rs") {
                return true;
            }
            if kind.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    false
}

/// #5316: the unindexed files whose own `#[test]` functions `cargo test`
/// provably never runs, so a narrow run that did not index them may still
/// read a definite `no_static_path`. Each must sit in a skipped `examples/`
/// or `benches/` target (cargo metadata: an example or bench with its
/// default `test = false`): it is that target's crate root
/// (`examples/demo.rs`), or a file of a multi-file target whose
/// `examples/<name>/main.rs` root is skipped. No live or unmodeled target may
/// own the file or its root, and the workspace mount scan must find no source
/// outside the two that may mount either into a running target (#14972,
/// #15262). Everything else is left to the caller's abstention: unavailable metadata, a deeper
/// module whose parent the scan cannot place, or any mount doubt.
pub(crate) fn unindexed_files_in_skipped_targets<'a>(
    workspace_root: &Path,
    files: impl IntoIterator<Item = &'a PathBuf>,
) -> BTreeSet<PathBuf> {
    let mut skipped = BTreeSet::new();
    let mut crate_roots = CrateRoots::default();
    let mut inventory = crate::analysis::workspace::ManifestInventory::default();
    let mut mounts: Option<Option<WorkspaceMountScan>> = None;
    for file in files {
        let Some(root) = skipped_dir_target_root(&mut crate_roots, workspace_root, file) else {
            continue;
        };
        if !inventory.crate_root_skipped_example_or_bench(workspace_root, &root)
            || !inventory.crate_root_unit_tests_skipped(workspace_root, &root)
            || inventory.crate_root_may_run(workspace_root, &root)
            || inventory.crate_root_may_run(workspace_root, file)
        {
            continue;
        }
        let scan = mounts.get_or_insert_with(|| {
            inventory
                .workspace_package_dirs(workspace_root)
                .and_then(|package_dirs| WorkspaceMountScan::read(workspace_root, &package_dirs))
        });
        let Some(scan) = scan.as_ref() else {
            return BTreeSet::new();
        };
        let chain: BTreeSet<&Path> = BTreeSet::from([root.as_path(), file.as_path()]);
        if chain.iter().all(|member| !scan.may_mount(member, &chain))
            && !scan.may_forward_module_outside(&chain)
        {
            skipped.insert(file.clone());
        }
    }
    skipped
}

/// The crate root of the default-skipped `examples/` or `benches/` target a
/// file belongs to by Cargo's layout: the file itself one level down, or the
/// `main.rs` of its `<dir>/<name>/` directory.
fn skipped_dir_target_root(
    crate_roots: &mut CrateRoots,
    workspace_root: &Path,
    file: &Path,
) -> Option<PathBuf> {
    let package_dir = crate_roots.package_manifest_dir(workspace_root, file)?;
    let relative = file.strip_prefix(&package_dir).ok()?;
    let mut components = relative.components();
    let dir = components.next()?.as_os_str();
    if dir != "examples" && dir != "benches" {
        return None;
    }
    let name = components.next()?.as_os_str();
    match components.next() {
        None => Some(file.to_path_buf()),
        Some(_) => Some(package_dir.join(dir).join(name).join("main.rs")),
    }
}

/// Upper bound on the files the mount scan reads; a larger tree is doubt.
const MOUNT_SCAN_FILE_LIMIT: usize = 20_000;

/// Every Rust source and `Cargo.toml` of the workspace on disk (#14962
/// review), read once per composition pass that has a skip candidate. The
/// walk covers the workspace root and every metadata member directory,
/// skipping `target` and hidden directories. A committed-history check reads
/// what `HEAD` holds: an uncommitted file is not in the scan, an edited one
/// contributes its committed text, and a deleted one still counts.
struct WorkspaceMountScan {
    sources: Vec<MountSource>,
    forwarding_sources: Vec<Option<PathBuf>>,
    spelled: module_reach::SpelledFiles,
}

struct MountSource {
    /// Workspace-relative path, when the file sits under the root.
    path: Option<PathBuf>,
    /// The text in ASCII lowercase.
    text: String,
    /// The module names the file declares, in ASCII lowercase.
    declared: BTreeSet<String>,
    /// A `path` attribute may move where its modules are looked up.
    remaps_modules: bool,
}

impl WorkspaceMountScan {
    /// `None` is doubt for the whole workspace: an unreadable file, a tree
    /// past [`MOUNT_SCAN_FILE_LIMIT`], or any source that may assemble a
    /// `mod` or `include!` operand the text cannot name (a dynamic
    /// `include!(concat!(env!("OUT_DIR"), ..))`, a macro-built `mod`) or that
    /// spells a `path`/`include!` operand with escapes.
    fn read(workspace_root: &Path, package_dirs: &BTreeSet<PathBuf>) -> Option<Self> {
        let absolute_root = std::path::absolute(workspace_root).ok()?;
        // Cargo's spelling: the package directories below come from it.
        let canonical_root = std::fs::canonicalize(workspace_root)
            .ok()
            .map(|root| crate::analysis::plain_drive_verbatim_path(&root, cfg!(windows)));
        let relative = |path: &Path| -> Option<PathBuf> {
            path.strip_prefix(&absolute_root)
                .ok()
                .or_else(|| {
                    canonical_root
                        .as_ref()
                        .and_then(|root| path.strip_prefix(root).ok())
                })
                .map(Path::to_path_buf)
        };
        // Only Cargo's build directories are skipped: `target` directly under
        // the workspace root or a member root, and `CARGO_TARGET_DIR`. A
        // `target` or hidden directory anywhere else may hold a mounted
        // module (`pub mod target;`, `#[path = ".gen/m.rs"]`), so it is read
        // (#14962 review). `.git` holds no sources.
        let mut build_dirs: BTreeSet<PathBuf> = BTreeSet::new();
        build_dirs.insert(absolute_root.join("target"));
        for dir in package_dirs {
            build_dirs.insert(dir.join("target"));
        }
        if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR")
            && let Ok(target_dir) = std::path::absolute(PathBuf::from(target_dir))
        {
            build_dirs.insert(target_dir);
        }
        let mut files: BTreeSet<PathBuf> = BTreeSet::new();
        let mut pending: Vec<PathBuf> = vec![absolute_root.clone()];
        pending.extend(package_dirs.iter().cloned());
        let mut visited: BTreeSet<PathBuf> = BTreeSet::new();
        while let Some(dir) = pending.pop() {
            if !visited.insert(dir.clone()) {
                continue;
            }
            let entries = crate::analysis::committed_source::read_dir_at(&dir).ok()?;
            for entry in entries {
                let entry = entry.ok()?;
                let path = entry.path();
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let kind = entry.file_type().ok()?;
                if kind.is_symlink() {
                    // A symlinked source or directory can alias the file
                    // under another name (`src/alias.rs -> ../../a/src/
                    // shared.rs`) that no text scan ties back to it: doubt.
                    // A directory link without Rust sources (`node_modules`,
                    // assets) aliases nothing (#14962 review n3).
                    let target_is_dir = std::fs::metadata(&path).is_ok_and(|meta| meta.is_dir());
                    if name.ends_with(".rs")
                        || (target_is_dir && linked_dir_may_hold_sources(&path))
                    {
                        return None;
                    }
                } else if kind.is_dir() {
                    if name != ".git" && !build_dirs.contains(&path) {
                        pending.push(path);
                    }
                } else if name.ends_with(".rs") || name == "Cargo.toml" {
                    files.insert(path);
                }
                if files.len() + pending.len() > MOUNT_SCAN_FILE_LIMIT {
                    return None;
                }
            }
        }
        let mut sources = Vec::with_capacity(files.len());
        for path in files {
            // The walk keeps any non-directory named `*.rs` or `Cargo.toml`,
            // a FIFO or device included: read regular files only, bounded
            // (#17514).
            let bytes = committed_bytes_at(&path)
                .unwrap_or_else(|| crate::bounded_input::read_repository_file_bytes(&path))
                .ok()?;
            let text = String::from_utf8(bytes).ok()?;
            let manifest = path.ends_with("Cargo.toml");
            sources.push((relative(&path), text, manifest));
        }
        let mut lowered = Vec::with_capacity(sources.len());
        let mut forwarding_sources = Vec::new();
        let mut spelled = module_reach::SpelledFiles::default();
        for (path, text, manifest) in sources {
            if stray_files::spells_a_path_with_escapes(&text) {
                return None;
            }
            if manifest {
                // A manifest names a file only as a target `path` or a
                // `build` script, and cargo metadata already lists every
                // target's `src_path`: `crate_root_may_run` asks it.
                spelled.read_manifest(&text);
                continue;
            }
            match mount_operand_doubt(&text) {
                MountOperandDoubt::Unbound => return None,
                MountOperandDoubt::ForwardedModule => forwarding_sources.push(path.clone()),
                MountOperandDoubt::None => {}
            }
            let mut declared = BTreeSet::new();
            stray_files::collect_declared_modules(&text, &mut declared);
            let remaps_modules = module_reach::remaps_module_paths(&text);
            let text = text.to_ascii_lowercase();
            spelled.read_source(&text);
            lowered.push(MountSource {
                path,
                text,
                declared,
                remaps_modules,
            });
        }
        Some(Self {
            sources: lowered,
            forwarding_sources,
            spelled,
        })
    }

    /// An invocation in a skipped ancestor cannot itself bring that ancestor
    /// into a running target. Outside the chain the macro may change the name
    /// or shape of the declaration, so keep the possible route.
    fn may_forward_module_outside(&self, chain: &BTreeSet<&Path>) -> bool {
        self.forwarding_sources
            .iter()
            .any(|path| path.as_deref().is_none_or(|path| !chain.contains(path)))
    }

    /// True when a source outside `chain` (the file and its own skipped
    /// ancestry) may compile `file` into another target: it spells the file
    /// name anywhere (a `#[path]`, an `include!`, a manifest `path`, a build
    /// script that writes a mount) or declares a `mod` of the file's stem
    /// where rustc would look for this file: a plain `mod tests;` reaches only
    /// below its own module directory (#22076). A
    /// `.../<dir>/mod.rs` is keyed on its directory (#14962 review): its stem
    /// is `<dir>`, and any spelling of `mod.rs` outside the chain counts as
    /// naming it, since a relative operand (`#[path = "../mod.rs"]`,
    /// `"foo/./mod.rs"`) need not spell `<dir>`. Names compare
    /// ASCII-case-insensitively.
    fn may_mount(&self, file: &Path, chain: &BTreeSet<&Path>) -> bool {
        let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
            return true;
        };
        let stem_source = if name == "mod.rs" {
            file.parent().and_then(Path::file_name)
        } else {
            file.file_stem()
        };
        let Some(stem) = stem_source.and_then(|stem| stem.to_str()) else {
            return true;
        };
        let name = name.to_ascii_lowercase();
        let stem = stem.to_ascii_lowercase();
        self.sources.iter().any(|source| {
            let path = source.path.as_deref();
            !path.is_some_and(|path| chain.contains(path))
                && (source.text.contains(name.as_str())
                    || (source.declared.contains(&stem)
                        && (source.remaps_modules
                            || module_reach::plain_module_may_reach(path, file, &self.spelled))))
        })
    }
}

/// What one package manifest lets the skip pass ask cargo metadata.
#[derive(Clone, Copy, Debug, Default)]
struct SkipPremise {
    /// The manifest may switch a crate root's unit tests off, so the
    /// metadata probe is worth spending (#14962, #14972).
    probe: bool,
    /// The manifest turns target auto-discovery off (`autolib`, `autobins`,
    /// `autoexamples`, `autotests` or `autobenches` = false), so a
    /// conventional crate root cargo metadata does not list is no target
    /// (#14972).
    undiscovered_roots: bool,
}

/// Cheap premise for the metadata probe (#14962): the package manifest sets
/// `test = false` on its `[lib]` table or on a `[[bin]]` entry, a `[[bin]]`
/// names `required-features`, an `[[example]]` or `[[bench]]` table exists,
/// a `[package]` `auto*` key is false, or an edition 2015 manifest declares
/// a target of a kind it then stops discovering (#14972, #15262, #15877). Sources under
/// `examples/` or `benches/` are a premise on their own (the caller adds
/// it). Anything else cannot
/// skip a crate root's unit tests, so no `cargo metadata` subprocess is
/// spent. An unreadable or unparsable manifest is no premise.
fn manifest_skip_premise(workspace_root: &Path, package_dir: &Path) -> SkipPremise {
    let Some(value) = crate::bounded_input::read_metadata_toml(
        workspace_root.join(package_dir).join("Cargo.toml"),
    )
    .ok()
    .and_then(|text| toml::from_str::<toml::Value>(&text).ok()) else {
        return SkipPremise::default();
    };
    let switches_off = |table: &toml::Value| {
        table.get("test").and_then(toml::Value::as_bool) == Some(false)
            || table.get("required-features").is_some()
    };
    // An explicit `auto* = false`, or edition 2015 with a declared target of
    // that kind (#15877), leaves a conventional root undiscovered.
    let undiscovered_roots = value.get("package").is_some_and(|package| {
        package.get("autolib").and_then(toml::Value::as_bool) == Some(false)
    }) || [
        ("autobins", "bin"),
        ("autoexamples", "example"),
        ("autotests", "test"),
        ("autobenches", "bench"),
    ]
    .iter()
    .any(|(key, section)| {
        !crate::analysis::workspace::discovers_targets(
            &value,
            || {
                let package = value.get("package")?.as_table()?;
                crate::analysis::workspace::inherited_workspace_edition(
                    package_dir,
                    package,
                    |dir| {
                        crate::bounded_input::read_metadata_toml(
                            workspace_root.join(dir).join("Cargo.toml"),
                        )
                        .ok()?
                        .parse::<toml::Table>()
                        .ok()
                    },
                )
            },
            key,
            section,
        )
    });
    let probe = undiscovered_roots
        || value.get("lib").is_some_and(switches_off)
        || value.get("example").is_some()
        || value.get("bench").is_some()
        || value
            .get("bin")
            .and_then(toml::Value::as_array)
            .is_some_and(|entries| entries.iter().any(switches_off));
    SkipPremise {
        probe,
        undiscovered_roots,
    }
}

/// The files positively outside every crate's module tree (#7426): plain
/// `src/<name>.rs` files of a package whose crate root is indexed, that no
/// resolved module or include edge reaches.
///
/// Fail closed. Nothing is reported while the workspace has an unresolved
/// include, a lexical-fallback file (which emits no `mod` declarations) or a
/// `#[path]` whose target is unknown, because any of those may compile an
/// unlinked file. A path a `cfg_attr` introduces is not unknown in that sense
/// when it is a string literal (#20309): the files it can name are known, and
/// only they stay unreported. Only the direct `src/<name>.rs` shape qualifies: its sole
/// possible parent is a crate root's top-level `mod <name>;`, which the
/// producer captures. Deeper files could be declared from an inline module,
/// which the producer does not capture, so they are never reported.
fn files_outside_module_tree(
    index: &RustIndex,
    workspace_root: &Path,
    resolutions: &[(PathBuf, Context, SourceRoleProvenance)],
) -> BTreeSet<PathBuf> {
    if !index.include_limitations.is_empty() {
        return BTreeSet::new();
    }
    let is_poisoning = |facts: &super::index::IndexedFileFacts| {
        facts.used_lexical_fallback
            || facts
                .module_declarations
                .iter()
                .any(|declaration| declaration.path_target == ModulePathTarget::Unknown)
    };
    let mut crate_roots = CrateRoots::default();
    // Files no known edge reaches and that are not a crate root.
    let unlinked: Vec<&PathBuf> = resolutions
        .iter()
        .filter(|(file, context, provenance)| {
            *context == Context::Production
                && provenance.edges.is_empty()
                && provenance.earliest_unresolved_reason.is_none()
                && !index.include_parents.contains_key(file)
                && !crate_roots.is_crate_root(workspace_root, file)
        })
        .map(|(file, _, _)| file)
        .collect();
    // Any lexical-fallback file or unknown `#[path]` may compile an unlinked
    // file, so the `src/<name>.rs` shape needs none anywhere. The stray shape
    // tolerates them in files that are themselves unlinked: a file no root
    // reaches never compiles its own declarations either, and a poisoning
    // file that is a root or is linked blocks every claim.
    let conditional_targets = conditional_module_targets(index);
    let mut invisible_declaration_scans: BTreeMap<PathBuf, PackageInvisibleDeclarationScan> =
        BTreeMap::new();
    let mut package_direct_src_stems: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    let poison_only_in_unlinked = index
        .files
        .iter()
        .filter(|(_, facts)| is_poisoning(facts))
        .all(|(file, _)| unlinked.contains(&file));
    let mut outside = BTreeSet::new();
    let mut stray_candidates = Vec::new();
    let mut manifest_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    for file in &unlinked {
        let Some(package_dir) = crate_roots.package_manifest_dir(workspace_root, file) else {
            continue;
        };
        let Ok(relative) = file.strip_prefix(&package_dir) else {
            continue;
        };
        if matches!(
            relative.components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(dir), Component::Normal(name)]
                if dir.to_str() == Some("src")
                    && name.to_str().is_some_and(|name| name.ends_with(".rs"))
        ) && let Some(stem) = file.file_stem().and_then(|stem| stem.to_str())
        {
            package_direct_src_stems
                .entry(normalized_package_dir(&package_dir))
                .or_default()
                .insert(stem.to_owned());
        }
    }
    for file in unlinked {
        let Some(package_dir) = crate_roots.package_manifest_dir(workspace_root, file) else {
            continue;
        };
        let Ok(relative) = file.strip_prefix(&package_dir) else {
            continue;
        };
        let package_root_indexed = ["lib.rs", "main.rs"].iter().any(|root| {
            index
                .files
                .contains_key(&package_dir.join("src").join(root))
        });
        if !package_root_indexed {
            continue;
        }
        let direct_src_module = matches!(
            relative.components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(dir), Component::Normal(name)]
                if dir.to_str() == Some("src")
                    && name.to_str().is_some_and(|name| name.ends_with(".rs"))
        );
        if direct_src_module {
            if conditional_targets
                .as_ref()
                .is_some_and(|targets| !targets.contains(file))
            {
                let scan = invisible_declaration_scans
                    .entry(normalized_package_dir(&package_dir))
                    .or_insert_with(|| {
                        let stems = stems_for_package(&package_direct_src_stems, &package_dir);
                        build_package_invisible_declaration_scan(
                            index,
                            workspace_root,
                            &package_dir,
                            &stems,
                        )
                    });
                if !scan.may_hide_declaration(file) {
                    outside.insert(file.clone());
                }
            }
        } else if poison_only_in_unlinked && stray_files::is_stray_shape(relative) {
            stray_candidates.push((file.clone(), package_dir.clone()));
            manifest_dirs.insert(package_dir);
        }
    }
    if !stray_candidates.is_empty() {
        // Every package manifest and member manifest may name a target path.
        for file in index.files.keys() {
            if let Some(dir) = crate_roots.package_manifest_dir(workspace_root, file) {
                manifest_dirs.insert(dir);
            }
        }
        manifest_dirs.extend(index.workspace_member_dirs.iter().map(|dir| {
            dir.strip_prefix(workspace_root)
                .unwrap_or(dir)
                .to_path_buf()
        }));
        outside.extend(stray_files::never_compiled(
            index,
            workspace_root,
            &manifest_dirs,
            &stray_candidates,
        ));
    }
    outside
}

/// The files the module declarations with an unresolved `#[path]` may load, or
/// `None` when a file read lexically or a path that is not a string literal
/// leaves the set open (#20309).
fn conditional_module_targets(index: &RustIndex) -> Option<BTreeSet<PathBuf>> {
    let mut targets = BTreeSet::new();
    for (file, facts) in &index.files {
        if facts.used_lexical_fallback {
            return None;
        }
        if facts
            .module_declarations
            .iter()
            .all(|declaration| declaration.path_target != ModulePathTarget::Unknown)
        {
            continue;
        }
        let literals = crate::analysis::syntax::unresolved_module_path_literals(&facts.source)?;
        for literal in literals {
            targets.insert(resolve_relative(&directory_of(file), &literal)?);
        }
    }
    Some(targets)
}

#[cfg(test)]
thread_local! {
    static INVISIBLE_DECLARATION_SOURCE_READS: Cell<usize> = const { Cell::new(0) };
    static INVISIBLE_DECLARATION_SOURCE_TRAVERSALS: Cell<usize> = const { Cell::new(0) };
    static INVISIBLE_DECLARATION_STEM_LOOKUPS: Cell<usize> = const { Cell::new(0) };
}

/// One pass over a package's indexed sources and `build.rs` for invisible
/// `mod` declarations (#20765).
struct PackageInvisibleDeclarationScan {
    macro_rules_or_cfg_if: bool,
    unreadable_source_doubt: bool,
    mentioned_candidate_stems: BTreeSet<String>,
}

impl PackageInvisibleDeclarationScan {
    /// True when a `mod <stem>` declaration for `file` could exist where the
    /// producer does not capture it: anywhere in the package's sources or build
    /// script as text (inline or nested modules, macro token trees), or when the
    /// package defines or uses a module-generating macro (`macro_rules!`,
    /// `cfg_if!`). Unreadable sources count as doubt.
    fn may_hide_declaration(&self, file: &Path) -> bool {
        let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) else {
            return true;
        };
        if self.unreadable_source_doubt || self.macro_rules_or_cfg_if {
            return true;
        }
        self.mentioned_candidate_stems.contains(stem)
    }
}

fn normalized_package_dir(package_dir: &Path) -> PathBuf {
    if package_dir.as_os_str().is_empty() || package_dir == Path::new(".") {
        PathBuf::new()
    } else {
        package_dir.to_path_buf()
    }
}

fn stems_for_package(
    stems_by_package: &BTreeMap<PathBuf, BTreeSet<String>>,
    package_dir: &Path,
) -> BTreeSet<String> {
    let normalized = normalized_package_dir(package_dir);
    if let Some(stems) = stems_by_package.get(&normalized) {
        return stems.clone();
    }
    if let Some(stems) = stems_by_package.get(package_dir) {
        return stems.clone();
    }
    BTreeSet::new()
}

fn mod_declaration_boundary_ok(text: &str, declaration_end: usize) -> bool {
    !text[declaration_end..]
        .chars()
        .next()
        .is_some_and(|next| crate::analysis::is_name_letter(next) || next == '_')
}

fn group_stems_by_byte_len(stems: &BTreeSet<String>) -> BTreeMap<usize, BTreeSet<&str>> {
    let mut buckets = BTreeMap::new();
    for stem in stems {
        buckets
            .entry(stem.len())
            .or_insert_with(BTreeSet::new)
            .insert(stem.as_str());
    }
    buckets
}

/// Mentioned direct `src/*.rs` candidate stems in one source text: one `mod `
/// pass, length-indexed byte checks, and per-stem next-eligible offsets after
/// each full `mod {stem}` attempt (matching the reference advance rule).
fn mentioned_candidate_stems_in_text(
    text: &str,
    stems_by_byte_len: &BTreeMap<usize, BTreeSet<&str>>,
    out: &mut BTreeSet<String>,
) {
    #[cfg(test)]
    INVISIBLE_DECLARATION_SOURCE_TRAVERSALS.with(|count| count.set(count.get() + 1));
    if stems_by_byte_len.is_empty() {
        return;
    }
    let mut next_eligible: BTreeMap<&str, usize> = BTreeMap::new();
    for (at, _) in text.match_indices("mod ") {
        let payload_start = at + 4;
        if payload_start > text.len() {
            continue;
        }
        let payload_tail = &text[payload_start..];
        for (&byte_len, stems) in stems_by_byte_len {
            let Some((payload, _)) = payload_tail.split_at_checked(byte_len) else {
                continue;
            };
            #[cfg(test)]
            INVISIBLE_DECLARATION_STEM_LOOKUPS.with(|count| count.set(count.get() + 1));
            let Some(&stem) = stems.get(payload) else {
                continue;
            };
            if at < next_eligible.get(stem).copied().unwrap_or(0) {
                continue;
            }
            let declaration_end = payload_start + byte_len;
            if mod_declaration_boundary_ok(text, declaration_end) {
                out.insert(stem.to_owned());
            }
            next_eligible.insert(stem, declaration_end);
        }
    }
}

fn read_source_for_invisible_declaration_scan(
    workspace_root: &Path,
    source: &Path,
) -> Result<String, std::io::Error> {
    #[cfg(test)]
    INVISIBLE_DECLARATION_SOURCE_READS.with(|count| count.set(count.get() + 1));
    crate::analysis::committed_source::read_text_at(&workspace_root.join(source))
}

#[cfg(test)]
pub(super) fn invisible_declaration_source_reads_reset() {
    INVISIBLE_DECLARATION_SOURCE_READS.with(|count| count.set(0));
}

#[cfg(test)]
pub(super) fn invisible_declaration_source_reads_take() -> usize {
    INVISIBLE_DECLARATION_SOURCE_READS.with(|count| {
        let value = count.get();
        count.set(0);
        value
    })
}

#[cfg(test)]
pub(super) fn invisible_declaration_source_traversals_reset() {
    INVISIBLE_DECLARATION_SOURCE_TRAVERSALS.with(|count| count.set(0));
    INVISIBLE_DECLARATION_STEM_LOOKUPS.with(|count| count.set(0));
}

#[cfg(test)]
pub(super) fn invisible_declaration_source_traversals_take() -> usize {
    INVISIBLE_DECLARATION_SOURCE_TRAVERSALS.with(|count| {
        let value = count.get();
        count.set(0);
        value
    })
}

#[cfg(test)]
pub(super) fn invisible_declaration_stem_lookups_take() -> usize {
    INVISIBLE_DECLARATION_STEM_LOOKUPS.with(|count| {
        let value = count.get();
        count.set(0);
        value
    })
}

fn direct_src_module_stems_under_package(
    index: &RustIndex,
    package_dir: &Path,
) -> BTreeSet<String> {
    let mut stems = BTreeSet::new();
    let package_dir = normalized_package_dir(package_dir);
    for path in index.files.keys() {
        if !path.starts_with(&package_dir) {
            continue;
        }
        let Ok(relative) = path.strip_prefix(&package_dir) else {
            continue;
        };
        if matches!(
            relative.components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(dir), Component::Normal(name)]
                if dir.to_str() == Some("src")
                    && name.to_str().is_some_and(|name| name.ends_with(".rs"))
        ) && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
        {
            stems.insert(stem.to_owned());
        }
    }
    stems
}

fn build_package_invisible_declaration_scan(
    index: &RustIndex,
    workspace_root: &Path,
    package_dir: &Path,
    candidate_stems: &BTreeSet<String>,
) -> PackageInvisibleDeclarationScan {
    let candidate_stems = if candidate_stems.is_empty() {
        direct_src_module_stems_under_package(index, package_dir)
    } else {
        candidate_stems.clone()
    };
    let stems_by_byte_len = group_stems_by_byte_len(&candidate_stems);
    let package_prefix = normalized_package_dir(package_dir);
    let build_rs = package_prefix.join("build.rs");
    let mut sources: Vec<PathBuf> = index
        .files
        .keys()
        .filter(|candidate| candidate.starts_with(&package_prefix))
        .cloned()
        .collect();
    if !sources.iter().any(|path| path == &build_rs) {
        sources.push(build_rs.clone());
    }
    let mut scan = PackageInvisibleDeclarationScan {
        macro_rules_or_cfg_if: false,
        unreadable_source_doubt: false,
        mentioned_candidate_stems: BTreeSet::new(),
    };
    for source in sources {
        match read_source_for_invisible_declaration_scan(workspace_root, &source) {
            Ok(text) => {
                if text.contains("macro_rules!") || text.contains("cfg_if") {
                    scan.macro_rules_or_cfg_if = true;
                }
                mentioned_candidate_stems_in_text(
                    &text,
                    &stems_by_byte_len,
                    &mut scan.mentioned_candidate_stems,
                );
            }
            Err(_) => {
                if source != build_rs {
                    scan.unreadable_source_doubt = true;
                }
            }
        }
    }
    scan
}

#[cfg(test)]
pub(super) fn module_may_be_declared_invisibly_reference(
    index: &RustIndex,
    workspace_root: &Path,
    package_dir: &Path,
    file: &Path,
) -> bool {
    let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) else {
        return true;
    };
    let declaration = format!("mod {stem}");
    let mut sources: Vec<PathBuf> = index
        .files
        .keys()
        .filter(|candidate| candidate.starts_with(package_dir))
        .cloned()
        .collect();
    sources.push(package_dir.join("build.rs"));
    sources.iter().any(|source| {
        let full = workspace_root.join(source);
        match crate::analysis::committed_source::read_text_at(&full) {
            Ok(text) => {
                text.contains("macro_rules!")
                    || text.contains("cfg_if")
                    || text
                        .match_indices(&declaration)
                        .any(|(at, _)| mod_declaration_boundary_ok(&text, at + declaration.len()))
            }
            Err(_) => source != &package_dir.join("build.rs"),
        }
    })
}

/// Grants the evidence-only `CfgTestModule` role to `Production` functions of
/// the given files, in both the per-file facts and the flat function list.
/// Existing evidence roles (executable tests, promoted expansions, same-file
/// cfg-test helpers) are never demoted: evidence roles union. A test-input
/// generator in a test-only module is test code like its inline twin, not a
/// visible stimulus change of compiled product source (#11545).
fn apply_cfg_test_module_grants(index: &mut RustIndex, granted: &BTreeSet<PathBuf>) {
    let grantable = |role: FunctionSourceRole| {
        matches!(
            role,
            FunctionSourceRole::Production | FunctionSourceRole::TestInputGenerator
        )
    };
    let local = granted
        .iter()
        .filter_map(|file| index.files.get(file))
        .flat_map(|file| file.functions.iter().copied())
        .filter(|&id| grantable(index.function_facts[id].source_role))
        .map(|id| (id, FunctionSourceRole::CfgTestModule))
        .collect::<Vec<_>>();
    let flat = index
        .function_order
        .iter()
        .copied()
        .filter(|&id| {
            let function = &index.function_facts[id];
            granted.contains(&function.file) && grantable(function.source_role)
        })
        .map(|id| (id, FunctionSourceRole::CfgTestModule))
        .collect::<Vec<_>>();
    index.apply_function_roles(flat, local);
}

/// Resolution outcome for one declaration's target path.
enum DeclarationTargets {
    /// Exactly one indexed child file.
    Exact(PathBuf),
    /// More than one indexed file matches the declaration (two claiming
    /// parents, or both default layouts present — the ambiguous E0761 shape).
    Ambiguous(Vec<PathBuf>),
    /// No indexed child (missing target, dynamic `#[path]`, or repository
    /// escape): no edge, fail closed.
    Unresolvable,
}

/// Resolves every indexed out-of-line module declaration to its child file,
/// keeping exactly one edge per child. Ambiguous resolution yields no edge:
/// the child keeps its standalone roles and records the ambiguity on its
/// provenance.
fn resolved_module_edges(
    index: &RustIndex,
    workspace_root: &Path,
    execution_parents: &mut BTreeMap<PathBuf, Vec<SourceRoleProvenanceEdge>>,
    unresolved_declaration: &mut bool,
) -> BTreeMap<PathBuf, Result<ModuleEdge, &'static str>> {
    let mut candidates: ModuleDeclarationOwnerCandidates = BTreeMap::new();
    let mut ambiguous: BTreeSet<PathBuf> = BTreeSet::new();
    // (declaring file, `mod` line, declaration text) -> simple cfg guard, for
    // exclusive-alternative and Kani-only detection below. The declaration
    // text is part of the key because two declarations can share a line
    // (`#[cfg(kani)] mod proofs; mod helpers;`, #13736 review): a guard must
    // never be read for a sibling declaration. A key reached by declarations
    // that disagree holds `None`, which grants nothing.
    let mut guards: GuardMap = BTreeMap::new();
    let literal_targets = |block_level: bool| {
        index
            .files
            .iter()
            .filter(|(_, facts)| !facts.used_lexical_fallback)
            .flat_map(move |(file, facts)| {
                let directory = file.parent().unwrap_or_else(|| Path::new(""));
                facts
                    .module_declarations
                    .iter()
                    .filter(move |declaration| {
                        declaration.block_level == block_level
                            && declaration.block_inline.is_empty()
                    })
                    .filter_map(move |declaration| {
                        let ModulePathTarget::Literal(literal) = &declaration.path_target else {
                            return None;
                        };
                        resolve_relative(directory, literal)
                    })
            })
            .filter(|file| index.files.contains_key(file))
            .collect::<Vec<_>>()
    };
    let mut containing_directory_files: BTreeSet<PathBuf> = literal_targets(false)
        .into_iter()
        .chain(index.include_parents.keys().cloned())
        .chain(index.include_targets.iter().cloned())
        .collect();
    // The anchors the item tree alone gives: block-level declarations are
    // not followed, so this is the reading without any block (#19985).
    let mut directory_anchors =
        module_directory_anchors(index, workspace_root, &containing_directory_files, false);
    let has_block_declarations = index.files.values().any(|facts| {
        !facts.used_lexical_fallback
            && facts
                .module_declarations
                .iter()
                .any(|declaration| declaration.block_level)
    });
    if has_block_declarations {
        // Files an item-level declaration loads keep those anchors: a block
        // that names the same file compiles a second copy whose children
        // libtest never runs, and must not make the first one ambiguous.
        let item_anchors = directory_anchors;
        let item_loaded = index
            .files
            .iter()
            .filter(|(_, facts)| !facts.used_lexical_fallback)
            .flat_map(|(file, facts)| {
                let directories = item_anchors.get(file);
                facts
                    .module_declarations
                    .iter()
                    .filter(|declaration| !declaration.block_level)
                    .flat_map(move |declaration| match &declaration.path_target {
                        ModulePathTarget::Unknown => Vec::new(),
                        ModulePathTarget::Literal(literal) => {
                            resolve_relative(&directory_of(file), literal)
                                .into_iter()
                                .collect()
                        }
                        ModulePathTarget::Default => directories
                            .into_iter()
                            .flatten()
                            .flat_map(|directory| default_candidates(directory, &declaration.name))
                            .collect(),
                    })
            })
            .filter(|file| index.files.contains_key(file))
            .collect::<BTreeSet<_>>();
        // A block-loaded file is loaded through `#[path]`, so it owns its
        // directory. One inside an inline module names its file below the
        // declaring file's module directory (#19984), which the anchors
        // decide: seed those targets and settle the anchors once more.
        containing_directory_files.extend(literal_targets(true));
        let mut block_anchors =
            module_directory_anchors(index, workspace_root, &containing_directory_files, true);
        let nested_block_targets = index
            .files
            .iter()
            .filter(|(_, facts)| !facts.used_lexical_fallback)
            .flat_map(|(file, facts)| {
                let directories = item_loaded
                    .contains(file)
                    .then(|| item_anchors.get(file))
                    .flatten()
                    .or_else(|| block_anchors.get(file));
                facts
                    .module_declarations
                    .iter()
                    .filter(|declaration| !declaration.block_inline.is_empty())
                    .flat_map(move |declaration| {
                        directories
                            .into_iter()
                            .flatten()
                            .filter_map(move |directory| {
                                nested_block_target(directory, declaration)
                            })
                    })
            })
            .filter(|file| {
                index.files.contains_key(file) && !containing_directory_files.contains(file)
            })
            .collect::<Vec<_>>();
        if !nested_block_targets.is_empty() {
            containing_directory_files.extend(nested_block_targets);
            block_anchors =
                module_directory_anchors(index, workspace_root, &containing_directory_files, true);
        }
        for file in &item_loaded {
            match item_anchors.get(file) {
                Some(anchors) => {
                    block_anchors.insert(file.clone(), anchors.clone());
                }
                None => {
                    block_anchors.remove(file);
                }
            }
        }
        directory_anchors = block_anchors;
    }
    let resolver = DeclarationResolver {
        index,
        directory_anchors,
    };

    for (file, facts) in &index.files {
        if facts.used_lexical_fallback || facts.module_declarations.is_empty() {
            continue;
        }
        // Both literal paths and default declarations inside include
        // fragments resolve from the physical fragment's directory. The
        // including unit remains an identity/role parent, not a file-search
        // anchor; rebasing it here can select a different physical child.
        for declaration in &facts.module_declarations {
            match resolver.declaration_targets(file, declaration) {
                DeclarationTargets::Unresolvable => {
                    // Dynamic, conditional, or out-of-repository `#[path]`
                    // targets grant nothing; there is no child identity to
                    // attach provenance to. The unseen child may mount
                    // indexed files, so they cannot read as orphans (#18314).
                    *unresolved_declaration = true;
                }
                DeclarationTargets::Ambiguous(children) => {
                    ambiguous.extend(children);
                }
                DeclarationTargets::Exact(child) => {
                    let text = format!("mod {};", declaration.name);
                    guards
                        .entry((file.clone(), declaration.line, text.clone()))
                        .and_modify(|existing| {
                            if *existing != declaration.cfg_guard {
                                *existing = None;
                            }
                        })
                        .or_insert_with(|| declaration.cfg_guard.clone());
                    candidates.entry(child).or_default().insert((
                        file.clone(),
                        declaration.line,
                        text,
                        declaration.requires_test,
                        declaration.block_level,
                    ));
                }
            }
        }
    }

    // #20044: `include!` pastes a fragment's text into its including unit,
    // so a block-level `#[path] mod` in a fragment that is not an indexed
    // Rust file (`include!("frag.inc")`) loads its target just like one
    // written in the includer: the target is compiled, but libtest never
    // runs its tests. The index holds no declaration facts for such a
    // fragment, so read them here and give each target a block-level edge
    // from the includer. A literal outside inline modules resolves beside
    // the fragment, one inside them below the includer's module directory.
    let mut fragment_crate_roots = CrateRoots::default();
    for (includer, line, fragment) in unindexed_include_fragments(index) {
        let Ok(Some(source)) = read_fragment(workspace_root, &fragment) else {
            continue;
        };
        let Some(declarations) = crate::analysis::syntax::block_module_declarations(&source) else {
            continue;
        };
        for declaration in declarations {
            let ModulePathTarget::Literal(literal) = &declaration.path_target else {
                continue;
            };
            let targets: Vec<PathBuf> = if declaration.block_inline.is_empty() {
                resolve_relative(&directory_of(&fragment), literal)
                    .into_iter()
                    .collect()
            } else {
                // An includer that declares no module of its own has no
                // anchors yet: it owns its directory on the same terms as
                // `module_directory_anchors` (a `#[path]` or `include!`
                // target, a crate root or a `mod.rs`/`lib.rs`/`main.rs`),
                // else its stem directory.
                let mut own_directory = || {
                    let file_name = includer.file_name().and_then(|name| name.to_str());
                    if containing_directory_files.contains(&includer)
                        || matches!(file_name, Some("mod.rs" | "lib.rs" | "main.rs"))
                        || fragment_crate_roots.is_crate_root(workspace_root, &includer)
                    {
                        directory_of(&includer)
                    } else {
                        ordinary_module_directory(&includer)
                    }
                };
                let directories = resolver
                    .directory_anchors
                    .get(&includer)
                    .cloned()
                    .unwrap_or_else(|| BTreeSet::from([own_directory()]));
                let mut targets: Vec<PathBuf> = directories
                    .iter()
                    .filter_map(|directory| nested_block_target(directory, &declaration))
                    .collect();
                // The module walk also reads the block below the fragment's
                // own directory (its `Included` anchor holds both bases):
                // rustc tracks the fragment's location for a `#[path]` its
                // text spells, so a target only that base names is loaded
                // the same way and needs the same block-level edge.
                if let Some(target) = nested_block_target(&directory_of(&fragment), &declaration)
                    && !targets.contains(&target)
                {
                    targets.push(target);
                }
                targets
            };
            for child in targets {
                if !index.files.contains_key(&child) {
                    continue;
                }
                candidates.entry(child).or_default().insert((
                    includer.clone(),
                    line,
                    format!("mod {};", declaration.name),
                    declaration.requires_test,
                    true,
                ));
            }
        }
    }

    // A block-level loader adds no parent to a file libtest runs anyway
    // (#19985): the file then reads as it does without the block. That is
    // granted only where the run is certain. Either an item-level
    // declaration in an integration-test root Cargo discovers and runs
    // (`tests/<name>.rs` or `tests/<name>/main.rs`) loads the file, or the
    // file is such a root itself; and every block naming it sits below that
    // root's `tests/` directory, so one package's test run covers both. An
    // item-level loader in any other file (a module, an unloaded file, a
    // switched-off or foreign target) proves no run, and both owners stay.
    let built_test_root_directory = |file: &Path| discovered_test_root_directory(index, file);
    for (child, owners) in &mut candidates {
        if !owners.iter().any(|owner| owner.4) {
            continue;
        }
        let blocks_sit_below = |tests: &Path| {
            owners
                .iter()
                .filter(|owner| owner.4)
                .all(|owner| owner.0.starts_with(tests))
        };
        let run_by_item_loader = owners.iter().any(|owner| {
            !owner.4
                && built_test_root_directory(&owner.0).is_some_and(|tests| blocks_sit_below(&tests))
        });
        if run_by_item_loader {
            owners.retain(|owner| !owner.4);
        } else if owners.iter().all(|owner| owner.4)
            && built_test_root_directory(child).is_some_and(|tests| blocks_sit_below(&tests))
        {
            owners.clear();
        }
    }
    candidates.retain(|_, owners| !owners.is_empty());

    let mut edges = BTreeMap::new();
    // Ambiguity is fail-closed per child: another declaration's multiple
    // default layouts mark the child ambiguous even when this declaration
    // has a single exact owner (two declarations can both reach the same
    // child file). The candidates loop runs first and skips ambiguous
    // children; the moved set then seeds their errors.
    let mut crate_roots = CrateRoots::default();
    for (child, owners) in &candidates {
        if ambiguous.contains(child)
            || (owners.len() > 1
                && !is_shared_integration_test_module(child, owners, &candidates)
                && !are_distinct_target_crate_roots(
                    index,
                    owners,
                    &candidates,
                    &ambiguous,
                    &mut crate_roots,
                    workspace_root,
                )
                && !are_exclusive_cfg_alternatives(owners, &guards))
        {
            edges.insert(child.clone(), Err(REASON_MODULE_AMBIGUOUS_PARENT));
        }
    }
    for child in ambiguous {
        edges
            .entry(child)
            .or_insert_with(|| Err(REASON_MODULE_AMBIGUOUS_PARENT));
    }
    for (child, owners) in candidates {
        // Multiple owners reach here only as the shared integration-test
        // helper layout, whose owners agree on context; the first owner in
        // deterministic order stands for all of them.
        if edges.contains_key(&child) {
            continue;
        }
        // Role agreement admits the edges, not a unique execution scope.
        // Retain every approved parent before selecting the role explanation.
        execution_parents.insert(
            child.clone(),
            owners
                .iter()
                .map(|(parent, line, declaration, requires_test, block_level)| {
                    SourceRoleProvenanceEdge {
                        kind: SourceRoleProvenanceEdgeKind::Module,
                        parent: parent.clone(),
                        child: child.clone(),
                        declaration: declaration.clone(),
                        line: *line,
                        requires_test: *requires_test,
                        block_level: *block_level,
                    }
                })
                .collect(),
        );
        // Only the exact positive `#[cfg(kani)]` guard: `not(kani)`,
        // `any(kani, ..)`, several cfgs and `cfg_attr` carry no simple guard
        // or a negated one, and keep the child in production. Every admitted
        // owner must carry it: exclusive `cfg(kani)` / `cfg(not(kani))`
        // alternatives compile the child in ordinary builds too.
        let cfg_kani = owners.iter().all(|(parent, line, declaration, _, _)| {
            guard_of(&guards, parent, *line, declaration)
                .is_some_and(|(predicate, negated)| predicate == "kani" && !negated)
        });
        if let Some((parent, line, declaration, requires_test, block_level)) =
            owners.iter().next().cloned()
        {
            edges.insert(
                child,
                Ok(ModuleEdge {
                    parent,
                    declaration,
                    line,
                    requires_test,
                    cfg_kani,
                    block_level,
                }),
            );
        }
    }
    edges
}

/// The `tests/` directory of `file` when it is an integration-test root Cargo
/// discovers and runs: `tests/<name>.rs` or `tests/<name>/main.rs`.
pub(in crate::analysis) fn discovered_test_root_directory(
    index: &RustIndex,
    file: &Path,
) -> Option<PathBuf> {
    if index.member_crates.is_plainly_built_test_root(file) {
        // Cargo refuses a package holding both `tests/<name>.rs` and
        // `tests/<name>/main.rs`, so neither runs.
        let twin = file.with_extension("").join("main.rs");
        return (!index.files.contains_key(&twin))
            .then(|| file.parent().map(Path::to_path_buf))
            .flatten();
    }
    // `tests/<name>/main.rs` is discovered under the same manifest rules
    // as `tests/<name>.rs`, unless both exist or a target table of
    // another name places its `path` on it.
    if file.file_name().is_none_or(|name| name != "main.rs") {
        return None;
    }
    let directory = file.parent()?;
    let tests = directory.parent()?;
    let flat = tests.join(format!("{}.rs", directory.file_name()?.to_str()?));
    (!index.files.contains_key(&flat)
        && index.member_crates.is_plainly_built_main_rs_test_root(file))
    .then(|| tests.to_path_buf())
}

/// Fragment bytes read for #20044, the include pass's own size bound.
const MAX_UNINDEXED_FRAGMENT_BYTES: u64 = 4 * 1024 * 1024;

/// `(includer, include! line, fragment)` for every file-level literal
/// `include!` whose target exists inside the repository but is not an
/// indexed Rust file (#20044).
fn unindexed_include_fragments(index: &RustIndex) -> Vec<(PathBuf, usize, PathBuf)> {
    index
        .include_limitations
        .iter()
        .filter(|limitation| limitation.reason_code == "rust_include_target_not_indexed")
        .flat_map(|limitation| {
            super::literal_include_fragments(index, limitation)
                .into_iter()
                .flatten()
                .map(|fragment| (limitation.parent.clone(), limitation.line, fragment))
        })
        .collect()
}

/// The files whose external docs ripr can read in full, with the text of each
/// file they include (#21271). A file with one unreadable include stays out,
/// so its docs may still call any function.
fn readable_external_docs(
    index: &RustIndex,
    workspace_root: &Path,
) -> (BTreeSet<PathBuf>, BTreeMap<PathBuf, String>) {
    let mut read = BTreeSet::new();
    let mut texts = BTreeMap::new();
    for (path, file) in &index.files {
        if file.external_docs != Some(true) {
            continue;
        }
        let included = crate::analysis::syntax::external_docs::literal_doc_includes(&file.source)
            .and_then(|targets| {
                targets
                    .iter()
                    .map(|target| {
                        let target = super::includes::repository_relative_target(path, target)?;
                        let text = read_fragment(workspace_root, &target).ok()??;
                        Some((target, text))
                    })
                    .collect::<Option<Vec<_>>>()
            });
        if let Some(included) = included {
            read.insert(path.clone());
            texts.extend(included);
        }
    }
    (read, texts)
}

/// Every file a literal `include!` pastes that is not an indexed Rust file,
/// inside an inline module or at file level.
fn fragments_outside_the_index(index: &RustIndex) -> BTreeSet<PathBuf> {
    index
        .include_limitations
        .iter()
        .filter_map(|limitation| super::literal_include_fragments(index, limitation))
        .flatten()
        .filter(|fragment| !index.files.contains_key(fragment))
        .collect()
}

/// An uncommitted fragment `HEAD` holds no readable regular file for.
struct RefusedAtHead;

/// The text of an unindexed `include!` fragment, or `None` when it cannot be
/// read, is too large or is not UTF-8. It reads the bytes the module files
/// are read from (`HEAD` for a dirty path under `--committed`) and drops a
/// leading byte-order mark, as rustc does.
fn read_fragment(workspace_root: &Path, fragment: &Path) -> Result<Option<String>, RefusedAtHead> {
    use crate::analysis::committed_source::{FragmentRead, read_include_fragment};
    let bytes = match read_include_fragment(workspace_root, fragment, MAX_UNINDEXED_FRAGMENT_BYTES)
    {
        FragmentRead::Bytes(bytes) => bytes,
        FragmentRead::RefusedAtHead => return Err(RefusedAtHead),
        FragmentRead::Unread => return Ok(None),
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(None);
    };
    Ok(Some(match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_string(),
        None => text,
    }))
}

/// The module name of a `mod <name>;` declaration text.
fn declared_name(declaration: &str) -> &str {
    declaration
        .strip_prefix("mod ")
        .and_then(|rest| rest.strip_suffix(';'))
        .unwrap_or(declaration)
}

/// Simple cfg guards keyed by (declaring file, `mod` line, declaration text).
type GuardMap = BTreeMap<(PathBuf, usize, String), Option<(String, bool)>>;

/// The simple cfg guard of exactly one declaration, if it has one.
fn guard_of<'a>(
    guards: &'a GuardMap,
    file: &Path,
    line: usize,
    declaration: &str,
) -> Option<&'a (String, bool)> {
    guards
        .get(&(file.to_path_buf(), line, declaration.to_string()))
        .and_then(Option::as_ref)
}

/// True when the owners are exactly two declarations in one file, guarded by
/// `#[cfg(X)]` and `#[cfg(not(X))]` for the same simple predicate, with the
/// same declaration text and test requirement. At most one is ever compiled,
/// so they are alternatives of one owner rather than competing parents (the
/// `rust-lang/log` `src/kv/mod.rs` `mod source;` shape). Any other shape,
/// including non-complementary or compound cfgs, stays ambiguous.
fn are_exclusive_cfg_alternatives(
    owners: &BTreeSet<(PathBuf, usize, String, bool, bool)>,
    guards: &GuardMap,
) -> bool {
    let mut iter = owners.iter();
    let (Some(first), Some(second), None) = (iter.next(), iter.next(), iter.next()) else {
        return false;
    };
    if first.0 != second.0 || first.2 != second.2 || first.3 != second.3 || first.4 != second.4 {
        return false;
    }
    match (
        guard_of(guards, &first.0, first.1, &first.2),
        guard_of(guards, &second.0, second.1, &second.2),
    ) {
        (Some((left, left_negated)), Some((right, right_negated))) => {
            left == right && left_negated != right_negated
        }
        _ => false,
    }
}

/// The idiomatic shared integration-test helper layout: several Cargo
/// integration-test crate roots (`tests/<name>.rs`) each declare the same
/// `mod common;` for `tests/common/mod.rs` (or `tests/common.rs`). Every
/// integration test is its own crate, so each owner compiles its own copy of
/// the module; the owners are not competing parents. The layout composes as
/// one context only when every owner is a direct `tests/` crate root in the
/// child's `tests/` directory, no owner is itself a module child, and every
/// declaration agrees on name and test requirement. Anything else stays
/// ambiguous and fails closed.
fn is_shared_integration_test_module(
    child: &Path,
    owners: &BTreeSet<(PathBuf, usize, String, bool, bool)>,
    candidates: &ModuleDeclarationOwnerCandidates,
) -> bool {
    let Some(tests_dir) = integration_test_module_tests_dir(child) else {
        return false;
    };
    let mut declarations = owners
        .iter()
        .map(|(_, _, declaration, requires_test, _)| (declaration, requires_test));
    let Some(first) = declarations.next() else {
        return false;
    };
    declarations.all(|other| other == first)
        && owners.iter().all(|(parent, _, _, _, _)| {
            parent.parent() == Some(tests_dir)
                && parent.extension().is_some_and(|ext| ext == "rs")
                && !candidates.contains_key(parent)
        })
}

/// Several Cargo target crate roots (benches, examples, bins, integration
/// tests, or manifest-declared target paths) each declare the same shared file,
/// typically with `#[path = "../shared.rs"] mod shared;` (the tracing
/// `benches/shared.rs` and crossbeam-channel `benchmarks/message.rs` shapes).
/// Every root is its own compilation unit, so the child is compiled once per
/// crate and the owners never compete inside one module graph. Holds only when
/// every owner is a distinct file that is a Cargo target root, no owner is
/// itself a module child or an `include!` target (an included root can sit
/// behind a `#[cfg(test)]` or other context the owners would no longer share),
/// and all declarations agree on name and test requirement. Non-root owners (two ordinary modules of one crate) stay
/// ambiguous and fail closed.
fn are_distinct_target_crate_roots(
    index: &RustIndex,
    owners: &BTreeSet<(PathBuf, usize, String, bool, bool)>,
    candidates: &ModuleDeclarationOwnerCandidates,
    ambiguous: &BTreeSet<PathBuf>,
    crate_roots: &mut CrateRoots,
    workspace_root: &Path,
) -> bool {
    // An unresolved include anywhere may reach an owner through context the
    // index cannot see, so no owner's context is established (the same
    // fail-closed guard as `files_outside_module_tree`).
    if !index.include_limitations.is_empty() {
        return false;
    }
    let mut declarations = owners
        .iter()
        .map(|(_, _, declaration, requires_test, _)| (declaration, requires_test));
    let Some(first) = declarations.next() else {
        return false;
    };
    let distinct_files = owners
        .iter()
        .map(|(parent, _, _, _, _)| parent)
        .collect::<BTreeSet<_>>()
        .len();
    declarations.all(|other| other == first)
        && distinct_files == owners.len()
        && owners.iter().all(|(parent, _, _, _, _)| {
            !candidates.contains_key(parent)
                && !ambiguous.contains(parent)
                && !index.include_parents.contains_key(parent)
                && !index.include_targets.contains(parent)
                && crate_roots.is_crate_root(workspace_root, parent)
        })
}

/// The `tests/` directory owning a `tests/<m>/mod.rs` or `tests/<m>.rs`
/// module file, when the file has that shape.
fn integration_test_module_tests_dir(child: &Path) -> Option<&Path> {
    let parent = child.parent()?;
    let tests_dir = if child.file_name().and_then(|name| name.to_str()) == Some("mod.rs") {
        parent.parent()?
    } else {
        parent
    };
    (tests_dir.file_name().and_then(|name| name.to_str()) == Some("tests")).then_some(tests_dir)
}

/// Retain each physical file's possible search directories. A file reached
/// through an ordinary module and a literal path/include can have two anchors.
/// Propagating both through default declarations prevents a descendant from
/// silently disappearing when the single-identity index cannot represent the
/// two occurrences separately. Each file has at most a containing-directory
/// and an ordinary stem-directory anchor, so the work queue remains bounded.
fn module_directory_anchors(
    index: &RustIndex,
    workspace_root: &Path,
    containing_directory_files: &BTreeSet<PathBuf>,
    follow_block_declarations: bool,
) -> BTreeMap<PathBuf, BTreeSet<PathBuf>> {
    let mut crate_roots = CrateRoots::default();
    let mut pending = index
        .files
        .iter()
        .filter(|(_, facts)| !facts.used_lexical_fallback && !facts.module_declarations.is_empty())
        .map(|(file, _)| {
            let file_name = file.file_name().and_then(|name| name.to_str());
            let directory = if containing_directory_files.contains(file)
                || matches!(file_name, Some("mod.rs" | "lib.rs" | "main.rs"))
                || crate_roots.is_crate_root(workspace_root, file)
            {
                directory_of(file)
            } else {
                ordinary_module_directory(file)
            };
            (file.clone(), directory)
        })
        .collect::<Vec<_>>();
    let mut anchors: BTreeMap<PathBuf, BTreeSet<PathBuf>> = BTreeMap::new();
    while let Some((file, directory)) = pending.pop() {
        let Some(facts) = index.files.get(&file) else {
            continue;
        };
        if facts.used_lexical_fallback || facts.module_declarations.is_empty() {
            continue;
        }
        if !anchors
            .entry(file.clone())
            .or_default()
            .insert(directory.clone())
        {
            continue;
        }
        for declaration in &facts.module_declarations {
            if declaration.block_level && !follow_block_declarations {
                continue;
            }
            match &declaration.path_target {
                ModulePathTarget::Unknown => {}
                ModulePathTarget::Literal(literal) => {
                    let child = if declaration.block_inline.is_empty() {
                        resolve_relative(&directory_of(&file), literal)
                    } else {
                        nested_block_target(&directory, declaration)
                    };
                    if let Some(child) = child
                        && index.files.contains_key(&child)
                    {
                        pending.push((child.clone(), directory_of(&child)));
                    }
                }
                ModulePathTarget::Default => {
                    for child in default_candidates(&directory, &declaration.name) {
                        if index.files.contains_key(&child) {
                            pending.push((child.clone(), ordinary_module_directory(&child)));
                        }
                    }
                }
            }
        }
    }
    anchors
}

fn ordinary_module_directory(file: &Path) -> PathBuf {
    let directory = directory_of(file);
    if file.file_name().is_some_and(|name| name == "mod.rs") {
        return directory;
    }
    match file.file_stem() {
        Some(stem) => directory.join(stem),
        None => directory,
    }
}

fn default_candidates(directory: &Path, name: &str) -> [PathBuf; 2] {
    let name = name.strip_prefix("r#").unwrap_or(name);
    [
        directory.join(format!("{name}.rs")),
        directory.join(name).join("mod.rs"),
    ]
}

/// The file a block-level literal `#[path]` inside inline modules names
/// (#19984): the literal read below `<module directory>/<inline modules>/`.
/// `None` for any other declaration or a literal that does not resolve.
fn nested_block_target(
    module_directory: &Path,
    declaration: &ModuleDeclarationFact,
) -> Option<PathBuf> {
    let ModulePathTarget::Literal(literal) = &declaration.path_target else {
        return None;
    };
    if declaration.block_inline.is_empty() {
        return None;
    }
    let base = declaration
        .block_inline
        .iter()
        .fold(module_directory.to_path_buf(), |base, segment| {
            base.join(segment)
        });
    resolve_relative(&base, literal)
}

/// Resolves declarations against all directory anchors of their source file.
struct DeclarationResolver<'index> {
    index: &'index RustIndex,
    directory_anchors: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
}

impl DeclarationResolver<'_> {
    /// Resolves one declaration against the index. An exact string-literal
    /// `#[path]` resolves relative to the directory of the file physically
    /// containing the declaration (the Rust reference rule for non-inline
    /// `#[path]` targets, which differs from the default stem-directory
    /// rule). Default resolution checks both `<module-dir>/<name>.rs` and
    /// `<module-dir>/<name>/mod.rs`, retaining ambiguity when both exist.
    fn declaration_targets(
        &self,
        physical_file: &Path,
        declaration: &ModuleDeclarationFact,
    ) -> DeclarationTargets {
        match &declaration.path_target {
            ModulePathTarget::Unknown => DeclarationTargets::Unresolvable,
            ModulePathTarget::Literal(_) if !declaration.block_inline.is_empty() => {
                // In a block inside an inline module the literal is read
                // below the file's module directory (#19984), the directory
                // default children resolve from.
                let Some(directories) = self.directory_anchors.get(physical_file) else {
                    return DeclarationTargets::Unresolvable;
                };
                let indexed = directories
                    .iter()
                    .filter_map(|directory| nested_block_target(directory, declaration))
                    .filter(|candidate| self.index.files.contains_key(candidate))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>();
                if directories.len() > 1 && !indexed.is_empty() {
                    return DeclarationTargets::Ambiguous(indexed);
                }
                match indexed.as_slice() {
                    [] => DeclarationTargets::Unresolvable,
                    [single] => DeclarationTargets::Exact(single.clone()),
                    [..] => DeclarationTargets::Ambiguous(indexed.clone()),
                }
            }
            ModulePathTarget::Literal(literal) => {
                match resolve_relative(&directory_of(physical_file), literal) {
                    Some(child) if self.index.files.contains_key(&child) => {
                        DeclarationTargets::Exact(child)
                    }
                    _ => DeclarationTargets::Unresolvable,
                }
            }
            ModulePathTarget::Default => {
                let Some(directories) = self.directory_anchors.get(physical_file) else {
                    return DeclarationTargets::Unresolvable;
                };
                let indexed = directories
                    .iter()
                    .flat_map(|directory| default_candidates(directory, &declaration.name))
                    .filter(|candidate| self.index.files.contains_key(candidate))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>();
                if directories.len() > 1 && !indexed.is_empty() {
                    // Even if only one candidate exists in this index, the
                    // other occurrence has an unresolved physical context.
                    return DeclarationTargets::Ambiguous(indexed);
                }
                match indexed.as_slice() {
                    [] => DeclarationTargets::Unresolvable,
                    [single] => DeclarationTargets::Exact(single.clone()),
                    // Both default layouts indexed at once: ambiguous.
                    [..] => DeclarationTargets::Ambiguous(indexed.clone()),
                }
            }
        }
    }
}

/// Crate-root identity for default module resolution (#3533 review).
///
/// Rust resolves `mod name;` in a crate root relative to the root file's
/// containing directory regardless of the root's filename, while an ordinary
/// module file resolves children under the directory named after its own
/// stem. Treating every non-`lib.rs`/`main.rs` file as an ordinary module
/// mis-anchors a custom-named crate root (`[lib] path = "source/root.rs"`)
/// and every integration-test, bench, and example target file.
///
/// Crate roots are recognized statically, in two fail-closed ways:
/// - layout autodiscovery, relative to the nearest ancestor directory that
///   contains a `Cargo.toml`: `src/lib.rs`, `src/main.rs`, one file directly
///   under `src/bin/`, and one file directly under `tests/`, `benches/`, or
///   `examples/`;
/// - manifest declaration: any `path = ...` on `[lib]`, `[[bin]]`,
///   `[[test]]`, `[[bench]]`, or `[[example]]` of that manifest.
///
/// A file with no ancestor manifest keeps the stem-directory rule (the
/// status quo for fixture trees and manifest-less scans). Every lookup is
/// memoized for the composition pass, so the filesystem cost is bounded by
/// the distinct declaring files and their bounded ancestor walks.
#[derive(Default)]
struct CrateRoots {
    verdicts: BTreeMap<PathBuf, bool>,
    manifest_dirs: BTreeMap<PathBuf, Option<PathBuf>>,
    declared_roots: BTreeMap<PathBuf, Vec<PathBuf>>,
}

impl CrateRoots {
    fn is_crate_root(&mut self, workspace_root: &Path, file: &Path) -> bool {
        if let Some(verdict) = self.verdicts.get(file) {
            return *verdict;
        }
        let verdict = self.compute_is_crate_root(workspace_root, file);
        self.verdicts.insert(file.to_path_buf(), verdict);
        verdict
    }

    fn compute_is_crate_root(&mut self, workspace_root: &Path, file: &Path) -> bool {
        let Some(package_dir) = self.package_manifest_dir(workspace_root, file) else {
            return false;
        };
        let Ok(relative) = file.strip_prefix(&package_dir) else {
            return false;
        };
        if is_layout_autodiscovered_root(relative) {
            return true;
        }
        let declared = self.manifest_declared_roots(workspace_root, &package_dir);
        declared
            .iter()
            .any(|target| package_dir.join(target) == file)
    }

    /// The nearest ancestor directory (including the workspace root itself)
    /// that contains a `Cargo.toml`, memoized per directory. Walks are
    /// depth-bounded: exotic nesting past the bound keeps the stem rule.
    ///
    /// Every directory visited by a walk is memoized with the walk's resolved
    /// answer, not just with "this directory itself has no manifest" (#3533
    /// review): a cached `None` for an intermediate directory would stop a
    /// later sibling's walk before it reached an ancestor manifest, so two
    /// files in the same directory could disagree on crate-root identity
    /// depending on index iteration order.
    fn package_manifest_dir(&mut self, workspace_root: &Path, file: &Path) -> Option<PathBuf> {
        let mut cursor = file.parent().map(Path::to_path_buf)?;
        let mut visited: Vec<PathBuf> = Vec::new();
        let resolved: Option<PathBuf> = 'walk: {
            for _ in 0..=MAX_CONTEXT_CHAIN_DEPTH {
                if let Some(found) = self.manifest_dirs.get(&cursor) {
                    break 'walk found.clone();
                }
                if is_file_at(&workspace_root.join(&cursor).join("Cargo.toml")) {
                    self.manifest_dirs
                        .insert(cursor.clone(), Some(cursor.clone()));
                    break 'walk Some(cursor);
                }
                visited.push(cursor.clone());
                if !cursor.pop() {
                    break 'walk None;
                }
            }
            // Depth bound exhausted: exotic nesting keeps the fail-closed
            // no-manifest answer.
            None
        };
        // Every visited directory shares this walk's nearest-ancestor answer:
        // they are all strict descendants of the directory it resolved at.
        for directory in visited {
            self.manifest_dirs.insert(directory, resolved.clone());
        }
        resolved
    }

    fn manifest_declared_roots(
        &mut self,
        workspace_root: &Path,
        package_dir: &Path,
    ) -> Vec<PathBuf> {
        if let Some(declared) = self.declared_roots.get(package_dir) {
            return declared.clone();
        }
        let declared = crate::bounded_input::read_metadata_toml(
            workspace_root.join(package_dir).join("Cargo.toml"),
        )
        .map(|text| {
            crate::analysis::workspace::declared_crate_root_paths_from_manifest(&text, package_dir)
        })
        .unwrap_or_default();
        self.declared_roots
            .insert(package_dir.to_path_buf(), declared.clone());
        declared
    }
}

/// True when `relative` (a file path relative to its package directory)
/// matches Cargo's autodiscovered target layout: `src/lib.rs`, `src/main.rs`,
/// one file directly under `src/bin/`, or one file directly under `tests/`,
/// `benches/`, or `examples/`. Deeper files are module children, not roots.
fn is_layout_autodiscovered_root(relative: &Path) -> bool {
    let name_of = |component: &std::path::Component| match component {
        Component::Normal(name) => Some(name.to_string_lossy().to_string()),
        _ => None,
    };
    let components: Vec<_> = relative.components().collect();
    match components.as_slice() {
        [first, file_name] => {
            let (Some(dir), Some(file_name)) = (name_of(first), name_of(file_name)) else {
                return false;
            };
            match dir.as_str() {
                "src" => matches!(file_name.as_str(), "lib.rs" | "main.rs"),
                "tests" | "benches" | "examples" => file_name.ends_with(".rs"),
                _ => false,
            }
        }
        [first, second, file_name] => {
            let (Some(first), Some(second), Some(file_name)) =
                (name_of(first), name_of(second), name_of(file_name))
            else {
                return false;
            };
            first == "src" && second == "bin" && file_name.ends_with(".rs")
        }
        _ => false,
    }
}

fn directory_of(file: &Path) -> PathBuf {
    file.parent().map(Path::to_path_buf).unwrap_or_default()
}

/// Resolves a `#[path]` literal against a base directory, rejecting absolute
/// targets and repository escapes the same way the include pass does.
pub(in crate::analysis) fn resolve_relative(base: &Path, literal: &str) -> Option<PathBuf> {
    if Path::new(literal).is_absolute() {
        return None;
    }
    let mut normalized = base.to_path_buf();
    for component in Path::new(literal).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => normalized.push(part),
            Component::ParentDir => {
                if !normalized.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!normalized.as_os_str().is_empty()).then_some(normalized)
}

/// Resolves each file's effective context with memoization, cycle guarding,
/// and a depth bound, producing the provenance chain alongside the verdict.
struct ContextResolver<'index> {
    module_edges: BTreeMap<PathBuf, Result<ModuleEdge, &'static str>>,
    include_parents: &'index BTreeMap<PathBuf, ResolvedIncludeParent>,
    memo: BTreeMap<PathBuf, (Context, SourceRoleProvenance)>,
    kani_memo: BTreeMap<PathBuf, bool>,
    invisible_owners: InvisibleOwners<'index>,
}

impl ContextResolver<'_> {
    /// True when `file` is compiled only under Kani (#13736): its resolved
    /// module edge is an exact `#[cfg(kani)]` declaration, or its module or
    /// include parent is itself Kani-only. A file both declared and included
    /// is Kani-only only when both contexts are. Unresolved, cyclic or
    /// over-deep chains, and module edges whose child could have an owner
    /// the producer does not capture (`InvisibleOwners`), answer `false`,
    /// which keeps production probing.
    fn cfg_kani_only(&mut self, file: &Path, depth: usize) -> bool {
        if let Some(&cached) = self.kani_memo.get(file) {
            return cached;
        }
        if depth > MAX_CONTEXT_CHAIN_DEPTH {
            return false;
        }
        // Seed `false` so a cycle through this file answers fail-closed.
        self.kani_memo.insert(file.to_path_buf(), false);
        let module_edge = match self.module_edges.get(file) {
            Some(Ok(edge)) => Some((
                edge.cfg_kani,
                edge.parent.clone(),
                declared_name(&edge.declaration).to_string(),
            )),
            Some(Err(_)) => {
                return false;
            }
            None => None,
        };
        let include_parent = self
            .include_parents
            .get(file)
            .map(|include| include.parent.clone());
        // Every module edge on the way must have no owner the producer could
        // not see: an inline, macro-generated or unindexed `mod name;` could
        // compile the file in an ordinary build.
        let module_kani = module_edge.map(|(gated, parent, name)| {
            (gated || self.cfg_kani_only(&parent, depth + 1))
                && self.invisible_owners.all_owners_visible(file, &name)
        });
        let include_kani = include_parent.map(|parent| self.cfg_kani_only(&parent, depth + 1));
        let kani = match (module_kani, include_kani) {
            (Some(module), Some(include)) => module && include,
            (Some(only), None) | (None, Some(only)) => only,
            (None, None) => false,
        };
        self.kani_memo.insert(file.to_path_buf(), kani);
        kani
    }

    fn context_with_provenance(&mut self, file: &Path) -> (Context, SourceRoleProvenance) {
        let mut visiting = BTreeSet::new();
        self.resolve(file, &mut visiting, 0)
    }

    fn resolve(
        &mut self,
        file: &Path,
        visiting: &mut BTreeSet<PathBuf>,
        depth: usize,
    ) -> (Context, SourceRoleProvenance) {
        if let Some(cached) = self.memo.get(file) {
            return cached.clone();
        }
        if depth > MAX_CONTEXT_CHAIN_DEPTH || !visiting.insert(file.to_path_buf()) {
            return (
                Context::Unresolved(REASON_MODULE_CYCLE_OR_DEPTH_LIMIT),
                SourceRoleProvenance {
                    edges: Vec::new(),
                    earliest_unresolved_reason: Some(
                        REASON_MODULE_CYCLE_OR_DEPTH_LIMIT.to_string(),
                    ),
                    outside_module_tree: false,
                },
            );
        }

        let module_edge = self.module_edges.get(file).cloned();
        let include_parent = self.include_parents.get(file).cloned();

        let result = match (module_edge, include_parent) {
            (Some(Err(reason)), _) => {
                let context = Context::Unresolved(reason);
                let provenance = SourceRoleProvenance {
                    edges: Vec::new(),
                    earliest_unresolved_reason: context.unresolved_reason(),
                    outside_module_tree: false,
                };
                (context, provenance)
            }
            (Some(Ok(edge)), None) => {
                let (parent_context, mut provenance) =
                    self.resolve(&edge.parent, visiting, depth + 1);
                let context = match (edge.requires_test, &parent_context) {
                    (true, _) => Context::RequiresTest,
                    (false, Context::RequiresTest) => Context::RequiresTest,
                    (false, Context::Production) => Context::Production,
                    (false, Context::Unresolved(reason)) => Context::Unresolved(reason),
                };
                provenance.edges.push(SourceRoleProvenanceEdge {
                    kind: SourceRoleProvenanceEdgeKind::Module,
                    parent: edge.parent,
                    child: file.to_path_buf(),
                    declaration: edge.declaration,
                    line: edge.line,
                    requires_test: edge.requires_test,
                    block_level: edge.block_level,
                });
                if provenance.earliest_unresolved_reason.is_none() {
                    provenance.earliest_unresolved_reason = context.unresolved_reason();
                }
                (context, provenance)
            }
            (None, Some(include)) => {
                let (parent_context, mut provenance) =
                    self.resolve(&include.parent, visiting, depth + 1);
                let parent_unresolved = parent_context.unresolved_reason();
                // A cfg-gated include invocation only exists in test builds,
                // so the fragment's content is test-only regardless of the
                // parent context (#3533 review).
                let context = if include.requires_test {
                    Context::RequiresTest
                } else {
                    parent_context
                };
                let requires_test =
                    include.requires_test || context.requires_test().unwrap_or(false);
                provenance.edges.push(SourceRoleProvenanceEdge {
                    kind: SourceRoleProvenanceEdgeKind::Include,
                    parent: include.parent.clone(),
                    child: file.to_path_buf(),
                    declaration: "include!".to_string(),
                    // The include pass keeps only the parent map, not the
                    // directive line; the edge is exactly identified by the
                    // parent/child pair.
                    line: 0,
                    requires_test,
                    block_level: false,
                });
                // The gate resolves the verdict, but an unresolved edge in
                // the ancestry still happened: keep naming it.
                if let Some(reason) = parent_unresolved
                    && provenance.earliest_unresolved_reason.is_none()
                {
                    provenance.earliest_unresolved_reason = Some(reason);
                }
                (context, provenance)
            }
            (Some(Ok(edge)), Some(include)) => {
                // Dual contextual ownership: compose only when both sides
                // agree on the verdict, naming the conflict otherwise (law 10).
                let (module_context, module_provenance) =
                    self.resolve(&edge.parent, visiting, depth + 1);
                let (include_context, include_provenance) =
                    self.resolve(&include.parent, visiting, depth + 1);
                let module_verdict = if edge.requires_test {
                    Some(true)
                } else {
                    module_context.requires_test()
                };
                // A cfg-gated invocation is test-only on its own (#3533
                // review); an unconditional include inherits its context.
                let include_verdict = if include.requires_test {
                    Some(true)
                } else {
                    include_context.requires_test()
                };
                let mut provenance = module_provenance;
                let mut edges = include_provenance.edges;
                edges.push(SourceRoleProvenanceEdge {
                    kind: SourceRoleProvenanceEdgeKind::Include,
                    parent: include.parent.clone(),
                    child: file.to_path_buf(),
                    declaration: "include!".to_string(),
                    line: 0,
                    requires_test: include_verdict.unwrap_or(false),
                    block_level: false,
                });
                provenance.edges.append(&mut edges);
                match (module_verdict, include_verdict) {
                    (Some(module_test), Some(include_test)) if module_test == include_test => {
                        provenance.edges.push(SourceRoleProvenanceEdge {
                            kind: SourceRoleProvenanceEdgeKind::Module,
                            parent: edge.parent,
                            child: file.to_path_buf(),
                            declaration: edge.declaration,
                            line: edge.line,
                            requires_test: edge.requires_test,
                            block_level: edge.block_level,
                        });
                        let context = if module_test {
                            Context::RequiresTest
                        } else {
                            Context::Production
                        };
                        // Earliest unresolved wins across BOTH chains: the
                        // include chain's reason must survive the merge.
                        if provenance.earliest_unresolved_reason.is_none() {
                            provenance.earliest_unresolved_reason =
                                include_provenance.earliest_unresolved_reason;
                        }
                        if provenance.earliest_unresolved_reason.is_none() {
                            provenance.earliest_unresolved_reason = context.unresolved_reason();
                        }
                        (context, provenance)
                    }
                    (Some(_), Some(_)) => {
                        provenance.earliest_unresolved_reason =
                            Some(REASON_MODULE_CONTEXT_CONFLICT.to_string());
                        (
                            Context::Unresolved(REASON_MODULE_CONTEXT_CONFLICT),
                            provenance,
                        )
                    }
                    (None, _) | (_, None) => {
                        let reason = module_context
                            .unresolved_reason()
                            .or_else(|| include_context.unresolved_reason())
                            .unwrap_or_else(|| REASON_MODULE_CONTEXT_CONFLICT.to_string());
                        provenance.earliest_unresolved_reason = Some(reason);
                        (
                            Context::Unresolved(REASON_MODULE_CONTEXT_CONFLICT),
                            provenance,
                        )
                    }
                }
            }
            (None, None) => (Context::Production, SourceRoleProvenance::default()),
        };

        visiting.remove(file);
        self.memo.insert(file.to_path_buf(), result.clone());
        result
    }
}
#[cfg(test)]
mod tests;

#[cfg(test)]
mod cycle_depth_tests;

#[cfg(test)]
mod invisible_module_declaration_tests;
