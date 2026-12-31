//! Forward/reverse path-dependency adjacency (#2969, slice B of #2665).
//!
//! Built deterministically in memory from the path-dependency edges captured
//! by slice A (#2968/#3037, see
//! [`crate::analysis::seam_cache::path_dependencies::PathDependencyEdge`]). No network, no
//! filesystem walking of dependencies, no Cargo invocation: node identities
//! are the captured repo-relative manifest paths and the lexically resolved
//! dependency paths, so the graph answers "which manifests does this manifest
//! reach through path dependencies" (forward) and "which manifests reach this
//! manifest" (reverse) without implying that any registry or external
//! dependency metadata was resolved. External dependency provenance stays
//! `unavailable`.
//!
//! Honesty contract:
//!
//! - all iteration is `BTreeMap`/`BTreeSet`-ordered, so no neighbor list or
//!   walk result depends on hash-map iteration order;
//! - edges without a resolved identity (`UnsupportedAbsolutePath`,
//!   `UnresolvedWorkspaceInheritance`, `InvalidDeclaration`) cannot
//!   participate in the adjacency; that gap is disclosed through
//!   `connected_edge_count` and the status detail, never silently dropped;
//! - a cycle terminates the walk and is disclosed as a cycle marker (the
//!   back-edge target), never recursed into;
//! - a non-empty capture-limitation list means the captured edge inventory is
//!   partial, so the status degrades to `limited` and says so;
//! - when no path dependency was declared at all the status is `complete`
//!   with an empty node set and the detail states that truthfully.
//!
//! Scope boundary: this module builds and exposes the graph, and (#2970
//! slice C) computes the reverse-dependency diff-scope expansion that the
//! Rust adapter feeds into the Draft/Fast package selection. Dep-driven
//! impact analysis beyond scope expansion is still future work.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use super::enclosing_package::EnclosingCargoPackage;

use crate::analysis::seam_cache::path_dependencies::{
    PathDependencySection, WorkspaceGraphProvenance, workspace_graph_provenance,
};

/// Build status of the path-dependency adjacency, disclosed alongside every
/// rendered neighbor list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathDependencyGraphStatus {
    /// Every scanned manifest was parsed and no capture limitation exists, so
    /// the adjacency covers the full captured edge inventory. An empty edge
    /// inventory is also `complete`: there were no path dependencies to walk.
    Complete,
    /// At least one capture limitation was reported, so the captured edge
    /// inventory is partial and the adjacency may be missing edges.
    Limited,
    /// No manifest was found in the scan root, so no adjacency was built.
    Unavailable,
}

impl PathDependencyGraphStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Limited => "limited",
            Self::Unavailable => "unavailable",
        }
    }
}

/// One reachability walk result: the transitively reachable manifests plus
/// the cycle markers cut to keep the walk finite.
///
/// Single-root reference for adjacency/cycle tests. Production scope
/// expansion uses the shared reverse union instead.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PathDependencyWalk {
    /// Manifest identities reached from the start node, sorted, excluding the
    /// start itself (a start that is re-entered through a cycle is disclosed
    /// in `cycle_manifests` instead of being listed as reached).
    reachable: Vec<String>,
    /// Targets of back-edges to manifests already on the current walk path,
    /// sorted. Non-empty means the walked subgraph is cyclic; the walk
    /// terminated by cutting these edges instead of recursing into them.
    ///
    /// Test disclosure only. The cycle cut uses `on_path`; production scope
    /// expansion reads `reachable` and does not consult this set.
    #[cfg(test)]
    cycle_manifests: Vec<String>,
}

#[cfg(test)]
impl PathDependencyWalk {
    /// Manifests reached from the start node, sorted, start excluded.
    pub(crate) fn reachable(&self) -> &[String] {
        &self.reachable
    }

    /// Cycle markers: back-edge targets already on the walk path, sorted.
    #[cfg(test)]
    pub(crate) fn cycle_manifests(&self) -> &[String] {
        &self.cycle_manifests
    }
}

/// Deterministic forward/reverse adjacency over captured path-dependency
/// edges. Nodes are repo-relative, `/`-separated manifest paths: the
/// declaring manifest, and the target identity formed from the lexically
/// resolved dependency path (a resolved directory `foo` names the manifest
/// `foo/Cargo.toml`; a resolved path that already names a `Cargo.toml` file
/// is kept as-is; the scan root names `Cargo.toml`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PathDependencyAdjacency {
    status: PathDependencyGraphStatus,
    detail: Option<String>,
    edge_count: usize,
    connected_edge_count: usize,
    nodes: BTreeSet<String>,
    forward: BTreeMap<String, BTreeSet<String>>,
    reverse: BTreeMap<String, BTreeSet<String>>,
    /// Captured forward path-dependency declarations per connected
    /// (declarer, target) pair, as `(Cargo section, declared dependency
    /// name)`, so a consumer can require a callable section and read the
    /// name a dependent's `use` paths must start with (#2972 review).
    /// Deduplicated like the neighbor sets: multiple declarations of the
    /// same target collapse to the set of (section, name) declarations.
    forward_declarations: BTreeMap<(String, String), BTreeSet<(PathDependencySection, String)>>,
}

impl PathDependencyAdjacency {
    /// Build the adjacency from the captured path-dependency edges in
    /// `provenance`. Pure: reads no filesystem and no network.
    pub(crate) fn build(provenance: &WorkspaceGraphProvenance) -> Self {
        // `unavailable` is reserved for an absent manifest scan. When the
        // capture still recorded limitations (a partial inventory), the
        // adjacency must disclose them as `limited` instead of taking this
        // shortcut and silently dropping the capture (#3613 review).
        if provenance.package_graph_status == "unavailable"
            && provenance.path_dependency_limitations.is_empty()
        {
            return Self {
                status: PathDependencyGraphStatus::Unavailable,
                detail: Some(
                    "no local Cargo.toml manifest was found; the path-dependency adjacency \
                     was not built"
                        .to_string(),
                ),
                edge_count: 0,
                connected_edge_count: 0,
                nodes: BTreeSet::new(),
                forward: BTreeMap::new(),
                reverse: BTreeMap::new(),
                forward_declarations: BTreeMap::new(),
            };
        }

        let edges = &provenance.path_dependency_edges;
        let mut forward: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut reverse: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut forward_declarations: BTreeMap<
            (String, String),
            BTreeSet<(PathDependencySection, String)>,
        > = BTreeMap::new();
        let mut nodes: BTreeSet<String> = BTreeSet::new();
        let mut connected_edge_count = 0usize;
        for edge in edges {
            // Only `Resolved` edges name a manifest that exists inside the
            // scan root. Outside-root, missing-target, absolute, and
            // invalid declarations stay disconnected: inventing a node for
            // them would fabricate a phantom workspace manifest in a
            // `complete` graph (#3613 review); they remain disclosed in
            // `edge_count` and the detail/limitations. The declaring
            // manifest joins the node set only through a connected edge so
            // a manifest whose every edge is disconnected does not appear
            // as an isolated participant.
            if edge.resolution
                != crate::analysis::seam_cache::path_dependencies::PathDependencyResolution::Resolved
            {
                continue;
            }
            let Some(resolved) = edge.resolved_path.as_deref() else {
                continue;
            };
            nodes.insert(edge.from_manifest.clone());
            let target = manifest_identity_from_resolved_path(resolved);
            nodes.insert(target.clone());
            forward
                .entry(edge.from_manifest.clone())
                .or_default()
                .insert(target.clone());
            forward_declarations
                .entry((edge.from_manifest.clone(), target.clone()))
                .or_default()
                .insert((edge.section, edge.dependency_name.clone()));
            reverse
                .entry(target)
                .or_default()
                .insert(edge.from_manifest.clone());
            connected_edge_count += 1;
        }

        let edge_count = edges.len();
        let status = if provenance.path_dependency_limitations.is_empty() {
            PathDependencyGraphStatus::Complete
        } else {
            PathDependencyGraphStatus::Limited
        };
        let detail = compose_detail(status, edge_count, connected_edge_count, provenance);
        Self {
            status,
            detail,
            edge_count,
            connected_edge_count,
            nodes,
            forward,
            reverse,
            forward_declarations,
        }
    }

    /// Disclosed build status for this adjacency.
    pub(crate) fn status(&self) -> PathDependencyGraphStatus {
        self.status
    }

    /// Human-readable status detail, present whenever there is a named
    /// boundary to disclose (unavailable scan, empty inventory, partial
    /// inventory, or edges that cannot participate).
    pub(crate) fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    /// Number of captured edges the adjacency was built from.
    pub(crate) fn edge_count(&self) -> usize {
        self.edge_count
    }

    /// Number of captured edges that carry a resolved identity and therefore
    /// participate in the adjacency. `edge_count - connected_edge_count` is
    /// the disclosed non-participating remainder.
    pub(crate) fn connected_edge_count(&self) -> usize {
        self.connected_edge_count
    }

    /// Every manifest that participates in at least one captured edge (either
    /// side), sorted. A crate declared by no path dependency — isolated from
    /// the path-dep graph — is not a node.
    pub(crate) fn nodes(&self) -> &BTreeSet<String> {
        &self.nodes
    }

    /// Whether `manifest` participates in the graph at all. Unknown manifests
    /// and crates with no path-dependency edges both return `false`.
    #[cfg(test)]
    pub(crate) fn contains_node(&self, manifest: &str) -> bool {
        self.nodes.contains(manifest)
    }

    /// Direct forward neighbors of `manifest` (the manifests it declares path
    /// dependencies on), sorted. `None` when the manifest has no outgoing
    /// connected edges, including when it is not a graph node.
    pub(crate) fn forward_neighbors(&self, manifest: &str) -> Option<&BTreeSet<String>> {
        self.forward.get(manifest)
    }

    /// Direct reverse neighbors of `manifest` (the manifests that declare a
    /// path dependency on it), sorted. `None` when nothing depends on the
    /// manifest through a connected path edge.
    pub(crate) fn reverse_neighbors(&self, manifest: &str) -> Option<&BTreeSet<String>> {
        self.reverse.get(manifest)
    }

    /// Captured forward path-dependency declarations from `manifest` (the
    /// declarer) to `target` (the dependency), as `(Cargo section, declared
    /// dependency name)`, when at least one connected edge joins them.
    /// `None` when the pair is not joined by any forward connected edge —
    /// including the reverse direction, which is a reverse-side relation
    /// only and is deliberately not reported here (#2972 review: a bare
    /// call in the declarer can only bind names the declarer's own
    /// dependency declarations provide). The declared name is the first
    /// path segment a dependent's `use` paths can start with (an alias
    /// when the declaration renames the package), so import-evidence
    /// consumers need it per declaration, not just the section.
    pub(crate) fn forward_dependency_declarations(
        &self,
        manifest: &str,
        target: &str,
    ) -> Option<&BTreeSet<(PathDependencySection, String)>> {
        self.forward_declarations
            .get(&(manifest.to_string(), target.to_string()))
    }

    /// Transitive forward reach: every manifest `manifest` reaches through
    /// path dependencies, with cycles cut and disclosed. `None` when the
    /// manifest is not a graph node.
    ///
    /// No production consumer yet: the #2970 diff-scope expansion walks the
    /// reverse direction (dependents), and forward scope expansion is not a
    /// stated contract. Test-only until that consumer exists.
    #[cfg(test)]
    pub(crate) fn forward_walk(&self, manifest: &str) -> Option<PathDependencyWalk> {
        self.walk(&self.forward, manifest)
    }

    /// Every manifest of `starts` and each one they reach through path
    /// dependencies.
    fn forward_reachable(&self, starts: impl IntoIterator<Item = String>) -> BTreeSet<String> {
        let mut pending: Vec<String> = starts.into_iter().collect();
        let mut reached = BTreeSet::new();
        while let Some(node) = pending.pop() {
            if let Some(neighbors) = self.forward.get(&node) {
                pending.extend(
                    neighbors
                        .iter()
                        .filter(|neighbor| !reached.contains(*neighbor))
                        .cloned(),
                );
            }
            reached.insert(node);
        }
        reached
    }

    /// Union of the single-root reverse walks, each excluding its own seed.
    /// A seed reached from another seed must still be included, even when
    /// their paths meet before cycling back to it. Retain up to two distinct
    /// origins per node: if further origins meet here, every descendant is
    /// already reachable from two seeds, at least one different from itself.
    /// Thus each node/edge expands at most twice, independent of seed count
    /// (ordered-map lookups still cost O(log nodes)). Borrow canonical names
    /// from the graph instead of cloning neighbor lists for every walk.
    fn reverse_reachable_union(&self, starts: impl IntoIterator<Item = String>) -> BTreeSet<&str> {
        let mut pending = VecDeque::new();
        for start in starts {
            if let Some(node) = self.nodes.get(start.as_str()) {
                pending.push_back((node.as_str(), node.as_str()));
            }
        }
        let mut sources = BTreeMap::<&str, (&str, Option<&str>)>::new();
        let mut reached = BTreeSet::new();
        while let Some((node, origin)) = pending.pop_front() {
            match sources.entry(node) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert((origin, None));
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    let (first, second) = entry.get_mut();
                    if *first == origin || second.is_some() {
                        continue;
                    }
                    *second = Some(origin);
                }
            }
            if node != origin {
                reached.insert(node);
            }
            for neighbor in self.reverse.get(node).into_iter().flatten() {
                #[cfg(test)]
                tests::WALK_EDGE_VISITS.with(|count| count.set(count.get() + 1));
                pending.push_back((neighbor.as_str(), origin));
            }
        }
        reached
    }

    /// Reference reverse reach: every manifest that reaches `manifest`
    /// through path dependencies, with cycles cut and disclosed. `None` when
    /// the manifest is not a graph node.
    #[cfg(test)]
    pub(crate) fn reverse_walk(&self, manifest: &str) -> Option<PathDependencyWalk> {
        self.walk(&self.reverse, manifest)
    }

    /// Iterative depth-first walk over one adjacency direction. `visited`
    /// expands each node once so shared subgraphs are walked once; a child
    /// already on the current path is a cycle back-edge: disclosed, never
    /// recursed. Together the two guards bound the walk to O(nodes + edges)
    /// steps on any input, cyclic or not.
    #[cfg(test)]
    fn walk(
        &self,
        adjacency: &BTreeMap<String, BTreeSet<String>>,
        start: &str,
    ) -> Option<PathDependencyWalk> {
        if !self.nodes.contains(start) {
            return None;
        }
        let empty: BTreeSet<String> = BTreeSet::new();
        let mut on_path: BTreeSet<String> = BTreeSet::new();
        on_path.insert(start.to_string());
        let mut visited: BTreeSet<String> = BTreeSet::new();
        let mut reachable: BTreeSet<String> = BTreeSet::new();
        #[cfg(test)]
        let mut cycles: BTreeSet<String> = BTreeSet::new();
        let mut stack: Vec<(String, std::vec::IntoIter<String>)> = Vec::new();
        let children = adjacency.get(start).unwrap_or(&empty);
        stack.push((
            start.to_string(),
            children.iter().cloned().collect::<Vec<_>>().into_iter(),
        ));
        loop {
            let advance = stack
                .last_mut()
                .and_then(|(_node, children)| children.next());
            match advance {
                Some(child) => {
                    #[cfg(test)]
                    tests::WALK_EDGE_VISITS.with(|count| count.set(count.get() + 1));
                    if on_path.contains(&child) {
                        #[cfg(test)]
                        cycles.insert(child);
                        continue;
                    }
                    if visited.contains(&child) {
                        continue;
                    }
                    visited.insert(child.clone());
                    reachable.insert(child.clone());
                    let grandchildren = adjacency
                        .get(&child)
                        .unwrap_or(&empty)
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .into_iter();
                    on_path.insert(child.clone());
                    stack.push((child, grandchildren));
                }
                None => match stack.pop() {
                    Some((node, _)) => {
                        on_path.remove(&node);
                    }
                    None => break,
                },
            }
        }
        Some(PathDependencyWalk {
            reachable: reachable.into_iter().collect(),
            #[cfg(test)]
            cycle_manifests: cycles.into_iter().collect(),
        })
    }
}

/// Reverse-dependency expansion of the diff-scope package set (#2970
/// slice C).
///
/// The diff-scope decision surface (`select_rust_files_for_mode`) narrows
/// Draft/Fast analysis to the packages that own changed files. A behavior
/// change in a path dependency can surface in every crate that depends on
/// it, so the reverse adjacency contributes the dependent package roots to
/// the scope decision. The base scope is never dropped: expansion only ever
/// adds packages, and a graph that could not be built (`unavailable`) or a
/// partial edge inventory (`limited`) is disclosed through
/// [`PathDependencyScopeExpansion::scope_disclosure`] instead of silently
/// narrowing the scope or silently pretending the reach was complete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PathDependencyScopeExpansion {
    status: PathDependencyGraphStatus,
    /// Package roots (forward-slash, trailing `/`, sorted) of manifests that
    /// reach a changed package through the reverse path-dependency adjacency.
    /// Empty when no changed package has dependents, including when the
    /// graph was unavailable.
    dependent_package_roots: BTreeSet<String>,
    /// Package roots that a changed or dependent package reaches through its
    /// own path dependencies (#23684). A test in the scope can name an item of
    /// these packages and of no other one that is left out. `None` when the
    /// graph is not `complete`, so the set could miss a package.
    supplier_package_roots: Option<BTreeSet<String>>,
    /// The discovered manifest directory prefixes behind this expansion, so
    /// consumers attribute unattributed files with the same nearest-manifest
    /// ownership rule the seeding used (#3616 review).
    manifest_dir_prefixes: Vec<String>,
    /// Set when the graph is unavailable because the analyzed root sits
    /// inside a Cargo package instead of being one (#20825).
    enclosing: Option<EnclosingCargoPackage>,
}

impl PathDependencyScopeExpansion {
    /// Discovered manifest directory prefixes (`/`-separated, trailing `/`,
    /// including the empty root prefix), sorted as produced by the walk.
    pub(crate) fn manifest_dir_prefixes(&self) -> &[String] {
        &self.manifest_dir_prefixes
    }
    /// Disclosed graph state behind this expansion. Production reads this
    /// field through `scope_disclosure`; the accessor is test-only.
    #[cfg(test)]
    pub(crate) fn status(&self) -> PathDependencyGraphStatus {
        self.status
    }

    /// Boundary disclosure for the scope decision. `Some` exactly when the
    /// graph state could have made the computed reach differ from the real
    /// dependency reach (`limited`: partial edge inventory; `unavailable`:
    /// no adjacency at all). A `complete` graph needs no disclosure: the
    /// walk covered the full captured edge inventory.
    pub(crate) fn scope_disclosure(&self) -> Option<String> {
        match self.status {
            PathDependencyGraphStatus::Complete => None,
            PathDependencyGraphStatus::Limited => Some(
                "ripr: path-dependency graph status is limited: reverse-dependency diff-scope \
                 expansion used a partial edge inventory and may have missed dependents"
                    .to_string(),
            ),
            PathDependencyGraphStatus::Unavailable => Some(
                self.enclosing
                    .as_ref()
                    .and_then(enclosed_root_disclosure)
                    .unwrap_or_else(|| {
                        "ripr: path-dependency graph status is unavailable: no local Cargo.toml \
                         manifest was found, so reverse-dependency diff-scope expansion did not \
                         run and the diff scope stays the changed packages"
                            .to_string()
                    }),
            ),
        }
    }

    /// Typed form of [`Self::scope_disclosure`] for the analysis outcome, so
    /// consumers that read the report instead of stderr (CI summaries, LSP,
    /// MCP, agents) see why dependents may be missing and what to do next.
    /// `None` exactly when the graph is `complete` (#10182).
    pub(crate) fn scope_limitation(
        &self,
    ) -> Result<Option<crate::analysis_outcome::AnalysisLimitation>, String> {
        use crate::analysis_outcome::{
            AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
            AnalysisStage,
        };
        let (detail, recovery) = match self.status {
            PathDependencyGraphStatus::Complete => return Ok(None),
            PathDependencyGraphStatus::Limited => (
                "The path-dependency graph is limited: at least one Cargo.toml could not be \
                 parsed, followed or read, so reverse-dependency scope expansion used a partial edge inventory \
                 and may have missed crates that depend on the changed packages, along with \
                 their tests.",
                "Fix any Cargo.toml that fails to parse (`cargo metadata` only lists workspace \
                 members, so check stray manifests too). ripr does not follow `[package] \
                 workspace = ...` redirects: inline or remove that package's `workspace = \
                 true` dependencies, or drop the redirect, and use UTF-8 manifest paths. \
                 Then re-run the analysis.",
            ),
            PathDependencyGraphStatus::Unavailable => (
                "The path-dependency graph is unavailable: no local Cargo.toml manifest was \
                 found, so reverse-dependency scope expansion did not run and the diff scope \
                 stays the changed packages; crates that depend on them, and their tests, were \
                 not searched.",
                "Run ripr from a Cargo workspace root (or restore the missing Cargo.toml), \
                 then re-run the analysis.",
            ),
        };
        let (mut detail, mut recovery) = (detail.to_string(), recovery.to_string());
        if self.status == PathDependencyGraphStatus::Unavailable
            && let Some(enclosing) = &self.enclosing
        {
            (detail, recovery) = enclosed_root_limitation(enclosing);
        }
        Ok(Some(
            AnalysisLimitation::new(
                AnalysisLimitationKind::ProducerFailure,
                AnalysisStage::LanguageAdapter,
                AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, recovery)?,
            )
            .with_detail(detail)?,
        ))
    }

    /// The packages the changed and dependent ones can call into, those
    /// included, or `None` when the graph may miss one.
    pub(crate) fn supplier_package_roots(&self) -> Option<&BTreeSet<String>> {
        self.supplier_package_roots.as_ref()
    }

    /// The computed dependent package roots, consuming the expansion.
    pub(crate) fn into_dependent_package_roots(self) -> BTreeSet<String> {
        self.dependent_package_roots
    }
}

/// The exact rerun for an enclosed root; `None` when the directory cannot be
/// spelled as a command argument.
fn enclosed_root_command(enclosing: &EnclosingCargoPackage) -> Option<String> {
    // Canonical, so already absolute; only a lossless spelling can be pasted.
    let root = crate::path_text::human_path(Path::new(enclosing.analysis_root.to_str()?));
    Some(format!(
        "ripr check --root {}",
        crate::agent::loop_commands::shell_arg(&root)
    ))
}

fn enclosed_root_disclosure(enclosing: &EnclosingCargoPackage) -> Option<String> {
    let command = enclosed_root_command(enclosing)?;
    Some(format!(
        "ripr: path-dependency graph status is unavailable: the analysis root is inside the \
         {} at {} and has no Cargo.toml of its own; run `{command}`",
        enclosing.noun(),
        crate::path_text::human_path(&enclosing.package_root)
    ))
}

/// Detail and recovery for an enclosed root. Both fields are bounded, and an
/// over-long one fails the whole run, so a deep path falls back to words.
pub(super) fn enclosed_root_limitation(enclosing: &EnclosingCargoPackage) -> (String, String) {
    use crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS as MAX;
    let noun = enclosing.noun();
    let detail_for = |place: &str| {
        format!(
            "The selected root is inside the {noun}{place} and has no Cargo.toml of its \
             own, so the path-dependency graph is unavailable: code and tests outside this \
             directory were not analyzed."
        )
    };
    let shown = crate::path_text::human_path(&enclosing.package_root);
    let mut detail = detail_for(&format!(" at `{shown}`"));
    if detail.chars().count() > MAX || detail.chars().any(char::is_control) {
        detail = detail_for("");
    }
    let recovery = enclosed_root_command(enclosing)
        // `--path` and `--exclude` match paths relative to the root, so a
        // pattern written for the selected directory needs its prefix.
        .map(|command| {
            format!(
                "Run `{command}` (keep your other options; `--path` and `--exclude` \
                 patterns are read from that root)."
            )
        })
        .filter(|recovery| recovery.chars().count() <= MAX)
        .unwrap_or_else(|| {
            "Rerun `ripr check` from the selected directory without `--root`.".to_string()
        });
    (detail, recovery)
}

/// Compute the reverse-dependency expansion for the changed package roots.
/// Reads the local manifest inventory (`workspace_graph_provenance`) and
/// walks the reverse adjacency; no network, no Cargo invocation. A changed
/// root whose manifest is not a graph node (no manifest at that root, or no
/// connected path edge anywhere) can still contribute through the
/// declared-target index when some manifest declared a path dependency on
/// it. `unattributed_changed_files` carries the repo-relative,
/// `/`-separated changed Rust files that the layout heuristics could not
/// place in any package; they are attributed to the nearest discovered
/// manifest directory (#3616 review).
pub(crate) fn reverse_dependent_scope_expansion(
    root: &Path,
    changed_package_roots: &BTreeSet<String>,
    unattributed_changed_files: &BTreeSet<String>,
) -> PathDependencyScopeExpansion {
    let manifest_dir_prefixes = crate::analysis::seam_cache::workspace_manifest_dir_prefixes(root);
    let provenance = workspace_graph_provenance(root);
    let mut expansion = expansion_from_provenance(
        &provenance,
        &manifest_dir_prefixes,
        changed_package_roots,
        unattributed_changed_files,
    );
    if expansion.status == PathDependencyGraphStatus::Unavailable {
        expansion.enclosing = crate::analysis::rust_subdirectory_of_cargo_package(root);
    }
    expansion
}

/// Pure core behind [`reverse_dependent_scope_expansion`]: the expansion
/// computed from one provenance snapshot plus the discovered manifest
/// directory prefixes. Kept separate so the deleted-target scenario can be
/// proved against synthetic provenance without a filesystem.
pub(crate) fn expansion_from_provenance(
    provenance: &WorkspaceGraphProvenance,
    manifest_dir_prefixes: &[String],
    changed_package_roots: &BTreeSet<String>,
    unattributed_changed_files: &BTreeSet<String>,
) -> PathDependencyScopeExpansion {
    // Fast path first: the heuristic package roots keep their existing
    // meaning, and the attribution fallback below only ever adds seeds for
    // files the heuristics dropped (#3616 review).
    let mut seed_roots: BTreeSet<String> = changed_package_roots.clone();
    // Custom Cargo target paths (`[[bin]] path = "bin/tool.rs"`, `[lib]
    // path = "lib/x.rs"`) match no layout heuristic, so those changed files
    // previously never seeded a package root and their dependents never
    // expanded. Attribute each unplaced file to the nearest discovered
    // manifest directory that is an ancestor of the file (longest prefix;
    // the root manifest is the empty prefix), using the same scan that
    // names the adjacency's manifests so the identities agree.
    for file in unattributed_changed_files {
        if let Some(directory) = manifest_dir_prefixes
            .iter()
            .filter(|prefix| file.starts_with(prefix.as_str()))
            .max_by_key(|prefix| prefix.len())
        {
            seed_roots.insert(directory.clone());
        }
    }

    let adjacency = PathDependencyAdjacency::build(provenance);
    // Declared-target index over every captured edge that carries a lexical
    // identity, resolution regardless (#3616 review): when a diff deletes
    // or renames a dependency directory, the declaring manifests' edges are
    // `TargetMissing` and stay disconnected after the #3613 hardening, but
    // the declarers remain real declared dependents of the identity they
    // named — and a build error is exactly when the dependents' tests
    // belong in scope. One hop, no walk, so cycles cannot loop here.
    let mut declared_dependents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for edge in &provenance.path_dependency_edges {
        let Some(resolved) = edge.resolved_path.as_deref() else {
            continue;
        };
        declared_dependents
            .entry(manifest_identity_from_resolved_path(resolved))
            .or_default()
            .insert(edge.from_manifest.clone());
    }

    let mut dependent_package_roots = adjacency
        .reverse_reachable_union(seed_roots.iter().map(|root| manifest_of_package_root(root)))
        .into_iter()
        .map(package_root_of_manifest)
        .collect::<BTreeSet<_>>();
    for changed in &seed_roots {
        let manifest = manifest_of_package_root(changed);
        if let Some(declarers) = declared_dependents.get(&manifest) {
            for declarer in declarers {
                dependent_package_roots.insert(package_root_of_manifest(declarer));
            }
        }
    }
    let supplier_package_roots = (adjacency.status() == PathDependencyGraphStatus::Complete)
        .then(|| {
            adjacency.forward_reachable(
                seed_roots
                    .iter()
                    .chain(&dependent_package_roots)
                    .map(|root| manifest_of_package_root(root)),
            )
        })
        .map(|manifests| {
            manifests
                .iter()
                .map(|manifest| package_root_of_manifest(manifest))
                .collect()
        });
    PathDependencyScopeExpansion {
        status: adjacency.status(),
        dependent_package_roots,
        supplier_package_roots,
        manifest_dir_prefixes: manifest_dir_prefixes.to_vec(),
        enclosing: None,
    }
}

/// Manifest identity of a `package_root`-shaped directory prefix: the empty
/// root is the scan-root manifest, every other root already ends in `/`.
fn manifest_of_package_root(package_root: &str) -> String {
    format!("{package_root}Cargo.toml")
}

/// `package_root`-shaped directory prefix of an adjacency manifest node.
/// A node that does not end in `Cargo.toml` cannot name a package root, so
/// the identity is kept as-is and matches no workspace file (fail closed:
/// nothing is selected through an unmappable node).
fn package_root_of_manifest(manifest: &str) -> String {
    manifest
        .strip_suffix("Cargo.toml")
        .unwrap_or(manifest)
        .to_string()
}

/// Node identity of one resolved dependency path. Cargo path dependencies
/// name either a directory (its manifest is `<dir>/Cargo.toml`) or a manifest
/// file directly; the resolved capture identity already uses `/` separators.
fn manifest_identity_from_resolved_path(resolved: &str) -> String {
    if resolved == "Cargo.toml" || resolved.ends_with("/Cargo.toml") {
        resolved.to_string()
    } else if resolved.is_empty() {
        "Cargo.toml".to_string()
    } else {
        format!("{resolved}/Cargo.toml")
    }
}

/// Status detail: name the honest boundary whenever one exists — a partial
/// edge inventory, an empty inventory, or edges that cannot participate
/// because they carry no resolved identity.
fn compose_detail(
    status: PathDependencyGraphStatus,
    edge_count: usize,
    connected_edge_count: usize,
    provenance: &WorkspaceGraphProvenance,
) -> Option<String> {
    let mut detail = match status {
        PathDependencyGraphStatus::Limited => Some(format!(
            "path-dependency edge capture reported {} limitation(s); the adjacency covers \
             a partial edge inventory",
            provenance.path_dependency_limitations.len()
        )),
        PathDependencyGraphStatus::Complete if edge_count == 0 => Some(
            "no path dependencies were declared in the scanned manifests; the adjacency \
             has no nodes"
                .to_string(),
        ),
        PathDependencyGraphStatus::Complete | PathDependencyGraphStatus::Unavailable => None,
    };
    let disconnected = edge_count - connected_edge_count;
    if disconnected > 0 {
        let boundary = format!(
            "{disconnected} of {edge_count} edges do not resolve to an existing \
             in-workspace manifest and do not participate in the adjacency"
        );
        detail = Some(match detail {
            Some(existing) => format!("{existing}; {boundary}"),
            None => boundary,
        });
    }
    detail
}

#[cfg(test)]
mod tests;
