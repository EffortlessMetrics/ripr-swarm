use super::*;
use crate::analysis::seam_cache::path_dependencies::{
    PathDependencyEdge, PathDependencyLimitation, PathDependencyLimitationKind,
    PathDependencyResolution, PathDependencySection, PathDependencySource,
    workspace_graph_provenance,
};
use std::path::{Path, PathBuf};

std::thread_local! {
    pub(super) static WALK_EDGE_VISITS: std::cell::Cell<usize> = const {
        std::cell::Cell::new(0)
    };
}

/// Exercise the production expansion, including graph construction and
/// the declared-target fallback. Each changed root reaches one shared
/// tail; the fallback alone reaches only c0, not the rest of that tail.
#[test]
fn expansion_shared_tail_visits_each_edge_at_most_twice() {
    let mut samples = Vec::new();
    for width in [16, 32, 64] {
        let changed = (0..width).map(|n| format!("r{n}/")).collect();
        let mut edges = (0..width)
            .map(|n| {
                edge_from_manifest(
                    "c0/Cargo.toml",
                    PathDependencyResolution::Resolved,
                    Some(&format!("r{n}")),
                )
            })
            .collect::<Vec<_>>();
        for n in 1..width {
            edges.push(edge_from_manifest(
                &format!("c{n}/Cargo.toml"),
                PathDependencyResolution::Resolved,
                Some(&format!("c{}", n - 1)),
            ));
        }
        let edge_count = edges.len();
        let provenance = WorkspaceGraphProvenance {
            package_graph_status: "complete".to_string(),
            path_dependency_edges: edges,
            ..WorkspaceGraphProvenance::default()
        };
        WALK_EDGE_VISITS.with(|count| count.set(0));
        let expansion = expansion_from_provenance(&provenance, &[], &changed, &BTreeSet::new());
        let visits = WALK_EDGE_VISITS.with(std::cell::Cell::get);
        assert_eq!(expansion.status(), PathDependencyGraphStatus::Complete);
        assert_eq!(
            expansion.into_dependent_package_roots(),
            (0..width).map(|n| format!("c{n}/")).collect(),
            "all shared-tail packages must be reached, with no changed roots added"
        );
        eprintln!("shared-tail seeds={width} edges={edge_count} visits={visits}");
        samples.push((width, edge_count, visits));
    }
    for (width, edges, visits) in samples {
        assert!(visits >= edges, "the nonempty traversal must actually run");
        assert!(
            visits <= 2 * edges,
            "{width} roots repeated shared graph work: {visits} visits for {edges} edges"
        );
    }
}

fn provenance_for_reverse_edges(edges: &[(&str, &str)]) -> WorkspaceGraphProvenance {
    WorkspaceGraphProvenance {
        package_graph_status: "complete".to_string(),
        path_dependency_edges: edges
            .iter()
            .map(|(dependency, dependent)| {
                edge_from_manifest(
                    &format!("{dependent}/Cargo.toml"),
                    PathDependencyResolution::Resolved,
                    Some(dependency),
                )
            })
            .collect(),
        ..WorkspaceGraphProvenance::default()
    }
}

#[test]
fn expansion_preserves_overlapping_seeds_and_cycle_roots() {
    let expand = |edges: &[(&str, &str)], changed: &[&str]| {
        expansion_from_provenance(
            &provenance_for_reverse_edges(edges),
            &[],
            &roots(changed),
            &BTreeSet::new(),
        )
        .into_dependent_package_roots()
    };
    assert_eq!(
        expand(&[("b", "a"), ("a", "c")], &["b/", "c/"]),
        roots(&["a/", "c/"]),
        "a changed seed still belongs in the union when another seed reaches it"
    );
    assert_eq!(
        expand(
            &[("a", "x"), ("b", "x"), ("c", "x"), ("x", "a")],
            &["a/", "b/", "c/"]
        ),
        roots(&["a/", "x/"]),
        "shared origins must propagate through a cycle back to another seed"
    );
    assert_eq!(
        expand(&[("a", "x"), ("x", "a")], &["a/"]),
        roots(&["x/"]),
        "a cycle alone does not put its sole seed in its own walk result"
    );
    assert_eq!(
        expand(&[("a", "a")], &["a/"]),
        roots(&["a/"]),
        "the unchanged declared-target fallback includes a directly self-dependent seed"
    );
}

/// The original per-root DFS is an independent oracle for every directed
/// three-node graph (including self edges) and every seed subset. Always
/// add an unknown seed, and account independently for the one-hop index.
#[test]
fn expansion_matches_per_seed_walks_on_all_three_node_graphs() {
    let names = ["a", "b", "c"];
    for graph_mask in 0..(1_usize << 9) {
        let mut edges = Vec::new();
        for (from, dependency) in names.iter().enumerate() {
            for (to, dependent) in names.iter().enumerate() {
                if graph_mask & (1 << (3 * from + to)) != 0 {
                    edges.push((*dependency, *dependent));
                }
            }
        }
        let provenance = provenance_for_reverse_edges(&edges);
        let adjacency = PathDependencyAdjacency::build(&provenance);
        for seed_mask in 0..8 {
            let mut changed = roots(&["ghost/"]);
            let mut expected = BTreeSet::new();
            for (seed, name) in names.iter().enumerate() {
                if seed_mask & (1 << seed) == 0 {
                    continue;
                }
                changed.insert(format!("{name}/"));
                if let Some(walk) = adjacency.reverse_walk(&format!("{name}/Cargo.toml")) {
                    expected.extend(walk.reachable().iter().map(|m| package_root_of_manifest(m)));
                }
                // Every captured edge here is resolved. The secondary
                // index contributes exactly the seed's direct callers.
                for &(dependency, dependent) in &edges {
                    if dependency == *name {
                        expected.insert(format!("{dependent}/"));
                    }
                }
            }
            let actual = expansion_from_provenance(&provenance, &[], &changed, &BTreeSet::new());
            assert_eq!(
                actual.into_dependent_package_roots(),
                expected,
                "graph={graph_mask}, seeds={seed_mask}"
            );
        }
    }
}

fn unique_dir(label: &str) -> PathBuf {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-path-dep-adjacency-{label}-{}-{nanos}",
        std::process::id()
    ))
}

fn write_manifest(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {}: {err}", parent.display()))?;
    }
    std::fs::write(&path, text).map_err(|err| format!("write {}: {err}", path.display()))
}

fn adjacency_for(root: &Path) -> PathDependencyAdjacency {
    PathDependencyAdjacency::build(&workspace_graph_provenance(root))
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

/// The task matrix: a -> b -> c through path dependencies plus an
/// unrelated crate d. Fails under a plausible wrong implementation such
/// as swapped forward/reverse maps (forward(a) would be empty and
/// reverse(c) would lose a) or an order-dependent build.
#[test]
fn adjacency_walks_forward_and_reverse_over_a_path_dep_chain() -> Result<(), String> {
    let root = unique_dir("chain");
    let _ = std::fs::remove_dir_all(&root);
    for (name, deps) in [
        ("a", "b = { path = \"../b\" }"),
        ("b", "c = { path = \"../c\" }"),
        ("c", ""),
        ("d", ""),
    ] {
        let mut manifest = format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
        if !deps.is_empty() {
            manifest.push_str(&format!("\n[dependencies]\n{deps}\n"));
        }
        write_manifest(&root, &format!("{name}/Cargo.toml"), &manifest)?;
    }

    let adjacency = adjacency_for(&root);
    assert_eq!(
        adjacency.status(),
        PathDependencyGraphStatus::Complete,
        "a fully parsed chain has no capture limitation"
    );
    assert_eq!(adjacency.edge_count(), 2);
    assert_eq!(adjacency.connected_edge_count(), 2);
    assert_eq!(adjacency.nodes().len(), 3, "d is isolated: {adjacency:?}");
    assert!(!adjacency.contains_node("d/Cargo.toml"));

    // Direct neighbors: forward is the declared direction, reverse the
    // depended-on direction. Swapping the two maps fails here first.
    assert_eq!(
        adjacency
            .forward_neighbors("a/Cargo.toml")
            .map(|set| set.len()),
        Some(1)
    );
    assert!(
        adjacency
            .forward_neighbors("a/Cargo.toml")
            .is_some_and(|set| set.contains("b/Cargo.toml"))
    );
    assert!(
        adjacency
            .forward_neighbors("b/Cargo.toml")
            .is_some_and(|set| set.contains("c/Cargo.toml"))
    );
    assert_eq!(adjacency.forward_neighbors("c/Cargo.toml"), None);
    assert!(
        adjacency
            .reverse_neighbors("c/Cargo.toml")
            .is_some_and(|set| set.contains("b/Cargo.toml"))
    );
    assert!(
        adjacency
            .reverse_neighbors("b/Cargo.toml")
            .is_some_and(|set| set.contains("a/Cargo.toml"))
    );
    assert_eq!(adjacency.reverse_neighbors("a/Cargo.toml"), None);

    // Transitive walks.
    let forward_a = adjacency
        .forward_walk("a/Cargo.toml")
        .ok_or_else(|| "a must be a graph node".to_string())?;
    assert_eq!(
        forward_a.reachable(),
        strings(&["b/Cargo.toml", "c/Cargo.toml"])
    );
    assert!(forward_a.cycle_manifests().is_empty());
    let forward_b = adjacency
        .forward_walk("b/Cargo.toml")
        .ok_or_else(|| "b must be a graph node".to_string())?;
    assert_eq!(forward_b.reachable(), strings(&["c/Cargo.toml"]));
    let reverse_c = adjacency
        .reverse_walk("c/Cargo.toml")
        .ok_or_else(|| "c must be a graph node".to_string())?;
    assert_eq!(
        reverse_c.reachable(),
        strings(&["a/Cargo.toml", "b/Cargo.toml"])
    );
    let reverse_a = adjacency
        .reverse_walk("a/Cargo.toml")
        .ok_or_else(|| "a must be a graph node".to_string())?;
    assert!(reverse_a.reachable().is_empty(), "nothing reaches a");

    // Isolated crate d: not a node, so both walks name that explicitly
    // instead of returning an empty walk.
    assert_eq!(adjacency.forward_walk("d/Cargo.toml"), None);
    assert_eq!(adjacency.reverse_walk("d/Cargo.toml"), None);

    // Deterministic rebuild: same input, byte-equal graph.
    assert_eq!(adjacency, adjacency_for(&root));

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// Cycles terminate and are disclosed as cycle markers: a walk over a
/// two-manifest cycle and over a crate feeding the cycle both finish.
#[test]
fn adjacency_cycle_walk_terminates_and_discloses_the_cycle_marker() -> Result<(), String> {
    let root = unique_dir("cycle");
    let _ = std::fs::remove_dir_all(&root);
    write_manifest(
        &root,
        "x/Cargo.toml",
        "[package]\nname = \"x\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\ny = { path = \"../y\" }\n",
    )?;
    write_manifest(
        &root,
        "y/Cargo.toml",
        "[package]\nname = \"y\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nx = { path = \"../x\" }\n",
    )?;
    write_manifest(
        &root,
        "z/Cargo.toml",
        "[package]\nname = \"z\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\ny = { path = \"../y\" }\n",
    )?;

    let adjacency = adjacency_for(&root);
    let walk_x = adjacency
        .forward_walk("x/Cargo.toml")
        .ok_or_else(|| "x must be a graph node".to_string())?;
    assert_eq!(walk_x.reachable(), strings(&["y/Cargo.toml"]));
    assert_eq!(
        walk_x.cycle_manifests(),
        strings(&["x/Cargo.toml"]),
        "re-entering the start through the cycle is the disclosed marker"
    );

    let walk_z = adjacency
        .forward_walk("z/Cargo.toml")
        .ok_or_else(|| "z must be a graph node".to_string())?;
    assert_eq!(
        walk_z.reachable(),
        strings(&["x/Cargo.toml", "y/Cargo.toml"])
    );
    assert_eq!(
        walk_z.cycle_manifests(),
        strings(&["y/Cargo.toml"]),
        "the back-edge into the already-visited cycle member is cut and named"
    );

    let reverse_x = adjacency
        .reverse_walk("x/Cargo.toml")
        .ok_or_else(|| "x must be a graph node".to_string())?;
    assert_eq!(
        reverse_x.reachable(),
        strings(&["y/Cargo.toml", "z/Cargo.toml"])
    );

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// A manifest declaring a path dependency on itself yields one deduped
/// self-neighbor and a disclosed self-cycle, not a non-terminating walk.
#[test]
fn adjacency_self_loop_deduplicates_and_discloses() -> Result<(), String> {
    let root = unique_dir("self-loop");
    let _ = std::fs::remove_dir_all(&root);
    write_manifest(
        &root,
        "s/Cargo.toml",
        "[package]\nname = \"s\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\ns = { path = \".\" }\n",
    )?;

    let adjacency = adjacency_for(&root);
    let neighbors = adjacency
        .forward_neighbors("s/Cargo.toml")
        .ok_or_else(|| "s must have forward neighbors".to_string())?;
    assert_eq!(
        neighbors.iter().collect::<Vec<_>>(),
        vec!["s/Cargo.toml"],
        "the self-loop is a single deduplicated neighbor"
    );
    let walk = adjacency
        .forward_walk("s/Cargo.toml")
        .ok_or_else(|| "s must be a graph node".to_string())?;
    assert!(walk.reachable().is_empty(), "the self-loop adds no reach");
    assert_eq!(walk.cycle_manifests(), strings(&["s/Cargo.toml"]));

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// Status honesty: no manifests means the graph was not built; manifests
/// without any path dependency mean a complete-but-empty graph that says
/// so; an unparsed manifest means the inventory is partial and the status
/// degrades to `limited`.
#[test]
fn adjacency_status_names_each_honesty_case() -> Result<(), String> {
    let missing_root = unique_dir("status-missing");
    let _ = std::fs::remove_dir_all(&missing_root);
    let missing = adjacency_for(&missing_root);
    assert_eq!(missing.status(), PathDependencyGraphStatus::Unavailable);
    assert_eq!(
        missing.detail(),
        Some("no local Cargo.toml manifest was found; the path-dependency adjacency was not built")
    );
    assert_eq!(missing.nodes().len(), 0);

    let empty_root = unique_dir("status-empty");
    let _ = std::fs::remove_dir_all(&empty_root);
    write_manifest(
        &empty_root,
        "Cargo.toml",
        "[package]\nname = \"solo\"\nversion = \"0.1.0\"\n",
    )?;
    let empty = adjacency_for(&empty_root);
    assert_eq!(empty.status(), PathDependencyGraphStatus::Complete);
    assert_eq!(empty.edge_count(), 0);
    assert_eq!(empty.nodes().len(), 0);
    assert_eq!(
        empty.detail(),
        Some(
            "no path dependencies were declared in the scanned manifests; the adjacency has no nodes"
        ),
        "an empty graph must say there were no path dependencies, not imply success silently"
    );

    let limited_root = unique_dir("status-limited");
    let _ = std::fs::remove_dir_all(&limited_root);
    write_manifest(&limited_root, "Cargo.toml", "[package\nname = \"broken\"\n")?;
    write_manifest(
        &limited_root,
        "ok/Cargo.toml",
        "[package]\nname = \"ok\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\ninner = { path = \"inner\" }\n",
    )?;
    write_manifest(
        &limited_root,
        "ok/inner/Cargo.toml",
        "[package]\nname = \"inner\"\nversion = \"0.1.0\"\n",
    )?;
    let limited = adjacency_for(&limited_root);
    assert_eq!(limited.status(), PathDependencyGraphStatus::Limited);
    assert!(
        limited
            .detail()
            .is_some_and(|detail| detail.contains("partial edge inventory"))
    );
    assert!(limited.contains_node("ok/Cargo.toml"));
    assert!(limited.contains_node("ok/inner/Cargo.toml"));

    let _ = std::fs::remove_dir_all(&empty_root);
    let _ = std::fs::remove_dir_all(&limited_root);
    Ok(())
}

/// The same target declared in two sections of one manifest collapses to
/// one neighbor: the adjacency is node-level, the counts stay edge-level.
#[test]
fn adjacency_deduplicates_multiple_declarations_of_the_same_target() -> Result<(), String> {
    let root = unique_dir("dedup");
    let _ = std::fs::remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"app\", \"tool\"]\n",
    )?;
    write_manifest(
        &root,
        "tool/Cargo.toml",
        "[package]\nname = \"tool\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        &root,
        "app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\ntool = { path = \"../tool\" }\n\n\
             [dev-dependencies]\ntool = { path = \"../tool\" }\n",
    )?;

    let adjacency = adjacency_for(&root);
    assert_eq!(adjacency.edge_count(), 2, "both section edges are captured");
    assert_eq!(adjacency.connected_edge_count(), 2);
    let neighbors = adjacency
        .forward_neighbors("app/Cargo.toml")
        .ok_or_else(|| "app must have forward neighbors".to_string())?;
    assert_eq!(
        neighbors.iter().collect::<Vec<_>>(),
        vec!["tool/Cargo.toml"],
        "two declarations of the same target are one adjacency neighbor"
    );
    assert_eq!(
        adjacency
            .forward_dependency_declarations("app/Cargo.toml", "tool/Cargo.toml")
            .map(|declarations| declarations.len()),
        Some(2),
        "both declared sections stay on the deduplicated pair"
    );

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #2972 review: the declaration-aware forward lookup keeps the captured
/// Cargo section and the declared dependency name per (declarer, target)
/// pair, deduplicated like the neighbor sets and absent for unconnected
/// pairs — including the reverse direction, which must not read as a
/// forward edge.
#[test]
fn forward_dependency_declarations_keep_section_and_declared_name() -> Result<(), String> {
    let root = unique_dir("sections");
    let _ = std::fs::remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"app\", \"tool\", \"buildtool\"]\n",
    )?;
    write_manifest(
        &root,
        "tool/Cargo.toml",
        "[package]\nname = \"tool\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        &root,
        "buildtool/Cargo.toml",
        "[package]\nname = \"buildtool\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        &root,
        "app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\ntool = { path = \"../tool\" }\n\n\
             [build-dependencies]\nbuildtool = { path = \"../buildtool\" }\n",
    )?;

    let adjacency = adjacency_for(&root);
    let tool_declarations = adjacency
        .forward_dependency_declarations("app/Cargo.toml", "tool/Cargo.toml")
        .ok_or_else(|| "the declared normal dependency must be connected".to_string())?;
    assert_eq!(
        tool_declarations.iter().collect::<Vec<_>>(),
        vec![&(PathDependencySection::Dependencies, "tool".to_string())]
    );
    let build_declarations = adjacency
        .forward_dependency_declarations("app/Cargo.toml", "buildtool/Cargo.toml")
        .ok_or_else(|| "the declared build dependency must be connected".to_string())?;
    assert_eq!(
        build_declarations.iter().collect::<Vec<_>>(),
        vec![&(
            PathDependencySection::BuildDependencies,
            "buildtool".to_string()
        )]
    );
    assert_eq!(
        adjacency.forward_dependency_declarations("tool/Cargo.toml", "app/Cargo.toml"),
        None,
        "the reverse direction is not a forward edge"
    );
    assert_eq!(
        adjacency.forward_dependency_declarations("ghost/Cargo.toml", "tool/Cargo.toml"),
        None,
        "an unknown declarer has no forward declarations"
    );

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// Edges without a resolved identity cannot participate; the remainder is
/// disclosed through the counts and the detail instead of being dropped
/// silently. Synthetic provenance keeps this matrix platform-free.
#[test]
fn adjacency_excludes_edges_without_resolved_identity_and_discloses_the_remainder()
-> Result<(), String> {
    let edges = vec![
        edge_with_resolution(PathDependencyResolution::Resolved, Some("lib/dep")),
        edge_with_resolution(PathDependencyResolution::UnsupportedAbsolutePath, None),
        edge_with_resolution(
            PathDependencyResolution::UnresolvedWorkspaceInheritance,
            None,
        ),
        edge_with_resolution(PathDependencyResolution::InvalidDeclaration, None),
    ];
    let provenance = WorkspaceGraphProvenance {
        package_graph_status: "complete".to_string(),
        path_dependency_edges: edges,
        path_dependency_limitations: Vec::new(),
        ..WorkspaceGraphProvenance::default()
    };
    let adjacency = PathDependencyAdjacency::build(&provenance);
    assert_eq!(adjacency.status(), PathDependencyGraphStatus::Complete);
    assert_eq!(adjacency.edge_count(), 4);
    assert_eq!(adjacency.connected_edge_count(), 1);
    assert_eq!(
        adjacency.detail(),
        Some(
            "3 of 4 edges do not resolve to an existing in-workspace manifest and do \
                 not participate in the adjacency"
        )
    );
    let neighbors = adjacency
        .forward_neighbors("app/Cargo.toml")
        .ok_or_else(|| "the connected edge must participate in the adjacency".to_string())?;
    assert_eq!(
        neighbors.iter().collect::<Vec<_>>(),
        vec!["lib/dep/Cargo.toml"]
    );
    Ok(())
}

/// A partial inventory with disconnected edges composes both disclosures
/// into one detail line.
#[test]
fn adjacency_limited_status_composes_both_disclosures() {
    let provenance = WorkspaceGraphProvenance {
        package_graph_status: "complete".to_string(),
        path_dependency_edges: vec![edge_with_resolution(
            PathDependencyResolution::UnsupportedAbsolutePath,
            None,
        )],
        path_dependency_limitations: vec![PathDependencyLimitation {
            manifest: "crates/app/Cargo.toml".to_string(),
            kind: PathDependencyLimitationKind::UnfollowedWorkspaceRedirect,
            detail: "redirect not followed".to_string(),
        }],
        ..WorkspaceGraphProvenance::default()
    };
    let adjacency = PathDependencyAdjacency::build(&provenance);
    assert_eq!(adjacency.status(), PathDependencyGraphStatus::Limited);
    let detail = adjacency.detail().unwrap_or_default();
    assert!(
        detail.contains("1 limitation(s)"),
        "the partial-inventory boundary must be named: {detail}"
    );
    assert!(
        detail.contains("1 of 1 edges do not resolve to an existing in-workspace manifest"),
        "the non-participating edge count must be named: {detail}"
    );
}

/// Outside-root and missing-target resolutions carry a lexical identity
/// but do not name an existing in-workspace manifest: they must stay
/// disconnected so receipts cannot report phantom or external manifests
/// as adjacency nodes (#3613 review).
#[test]
fn adjacency_excludes_outside_root_and_missing_target_edges() -> Result<(), String> {
    let mut stray = edge_with_resolution(PathDependencyResolution::TargetMissing, Some("ghost"));
    stray.from_manifest = "stray/Cargo.toml".to_string();
    let edges = vec![
        edge_with_resolution(PathDependencyResolution::Resolved, Some("lib/dep")),
        edge_with_resolution(
            PathDependencyResolution::ResolvedOutsideWorkspace,
            Some("../outside"),
        ),
        stray,
    ];
    let provenance = WorkspaceGraphProvenance {
        package_graph_status: "complete".to_string(),
        path_dependency_edges: edges,
        path_dependency_limitations: Vec::new(),
        ..WorkspaceGraphProvenance::default()
    };
    let adjacency = PathDependencyAdjacency::build(&provenance);
    assert_eq!(adjacency.edge_count(), 3);
    assert_eq!(adjacency.connected_edge_count(), 1);
    assert!(
        !adjacency.contains_node("../outside/Cargo.toml"),
        "an outside-root resolution must not become a node"
    );
    assert!(
        !adjacency.contains_node("ghost/Cargo.toml"),
        "a missing-target resolution must not become a node"
    );
    assert!(
        !adjacency.contains_node("stray/Cargo.toml"),
        "a manifest whose every edge is disconnected must not appear as an \
             isolated participant (#3613 review)"
    );
    assert!(
        adjacency
            .forward_neighbors("app/Cargo.toml")
            .is_some_and(
                |neighbors| neighbors.iter().collect::<Vec<_>>() == vec!["lib/dep/Cargo.toml"]
            ),
        "only the resolved in-workspace edge participates"
    );
    Ok(())
}

/// `unavailable` is reserved for an absent manifest scan: provenance that
/// captured a partial inventory plus limitations must stay `limited` with
/// its edges, not collapse into a bare `unavailable` that discards the
/// capture (#3613 review).
#[test]
fn unavailable_provenance_with_limitations_stays_limited_and_keeps_edges() {
    let provenance = WorkspaceGraphProvenance {
        package_graph_status: "unavailable".to_string(),
        path_dependency_edges: vec![edge_with_resolution(
            PathDependencyResolution::Resolved,
            Some("lib/dep"),
        )],
        path_dependency_limitations: vec![PathDependencyLimitation {
            manifest: "crates/app/Cargo.toml".to_string(),
            kind: PathDependencyLimitationKind::UnfollowedWorkspaceRedirect,
            detail: "redirect not followed".to_string(),
        }],
        ..WorkspaceGraphProvenance::default()
    };
    let adjacency = PathDependencyAdjacency::build(&provenance);
    assert_eq!(adjacency.status(), PathDependencyGraphStatus::Limited);
    assert_eq!(adjacency.connected_edge_count(), 1);
    assert!(
        adjacency
            .detail()
            .is_some_and(|detail| detail.contains("1 limitation(s)")),
        "the capture limitations must be disclosed: {:?}",
        adjacency.detail()
    );
}

fn edge_with_resolution(
    resolution: PathDependencyResolution,
    resolved_path: Option<&str>,
) -> PathDependencyEdge {
    PathDependencyEdge {
        from_manifest: "app/Cargo.toml".to_string(),
        section: PathDependencySection::Dependencies,
        target: None,
        dependency_name: "dep".to_string(),
        declared_path: Some("../dep".to_string()),
        resolved_path: resolved_path.map(str::to_string),
        resolution,
        source: PathDependencySource::Package,
    }
}

/// Identity normalization: directories gain `/Cargo.toml`, manifest-file
/// shapes are kept, and the scan root resolves to `Cargo.toml`.
#[test]
fn manifest_identity_from_resolved_path_normalizes_each_shape() {
    assert_eq!(manifest_identity_from_resolved_path("b"), "b/Cargo.toml");
    assert_eq!(
        manifest_identity_from_resolved_path("crates/shared"),
        "crates/shared/Cargo.toml"
    );
    assert_eq!(
        manifest_identity_from_resolved_path("shared/Cargo.toml"),
        "shared/Cargo.toml",
        "a declared path already naming a manifest is kept as-is"
    );
    assert_eq!(
        manifest_identity_from_resolved_path("Cargo.toml"),
        "Cargo.toml"
    );
    assert_eq!(
        manifest_identity_from_resolved_path(""),
        "Cargo.toml",
        "an empty resolution is the scan root manifest"
    );
}

/// A start node whose only role is being depended on (a reverse-side
/// leaf) is a node: its forward walk exists and is empty, which is
/// distinct from `None` (not a node at all).
#[test]
fn adjacency_reverse_leaf_has_an_empty_forward_walk() -> Result<(), String> {
    let root = unique_dir("reverse-leaf");
    let _ = std::fs::remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"app\", \"lib\"]\n",
    )?;
    write_manifest(
        &root,
        "lib/Cargo.toml",
        "[package]\nname = \"lib\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        &root,
        "app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nlib = { path = \"../lib\" }\n",
    )?;

    let adjacency = adjacency_for(&root);
    let walk = adjacency
        .forward_walk("lib/Cargo.toml")
        .ok_or_else(|| "lib must be a graph node".to_string())?;
    assert!(walk.reachable().is_empty());
    assert!(walk.cycle_manifests().is_empty());
    assert_eq!(adjacency.reverse_neighbors("app/Cargo.toml"), None);

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

// --- #2970 slice C: reverse-dependency diff-scope expansion ---

fn chain_workspace(root: &Path) -> Result<(), String> {
    // a <- b <- c: b declares a, c declares b. d is unrelated.
    write_manifest(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"a\", \"b\", \"c\", \"d\"]\n",
    )?;
    write_manifest(
        root,
        "a/Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        root,
        "b/Cargo.toml",
        "[package]\nname = \"b\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\na = { path = \"../a\" }\n",
    )?;
    write_manifest(
        root,
        "c/Cargo.toml",
        "[package]\nname = \"c\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nb = { path = \"../b\" }\n",
    )?;
    write_manifest(
        root,
        "d/Cargo.toml",
        "[package]\nname = \"d\"\nversion = \"0.1.0\"\n",
    )
}

fn roots(values: &[&str]) -> BTreeSet<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

/// Expansion with no unattributed files: the heuristic fast path.
fn expansion_for(root: &Path, changed: &BTreeSet<String>) -> PathDependencyScopeExpansion {
    reverse_dependent_scope_expansion(root, changed, &BTreeSet::new())
}

/// The task matrix: changing `a` reaches dependents `b` and `c` through
/// the reverse adjacency, the unrelated `d` contributes nothing, and the
/// direction is discriminated on both ends — expanding from `c` (which
/// nothing depends on) yields nothing. A swapped forward/reverse build
/// would fail both halves: `a` would reach nothing and `c` would reach
/// `b` and `a`.
#[test]
fn expansion_reaches_dependents_of_changed_packages_only() -> Result<(), String> {
    let root = unique_dir("expansion-chain");
    let _ = std::fs::remove_dir_all(&root);
    chain_workspace(&root)?;

    let from_a = expansion_for(&root, &roots(&["a/"]));
    assert_eq!(from_a.status(), PathDependencyGraphStatus::Complete);
    assert_eq!(
        from_a.scope_disclosure(),
        None,
        "a complete graph needs no scope disclosure"
    );
    assert_eq!(
        from_a.into_dependent_package_roots(),
        roots(&["b/", "c/"]),
        "changing a must bring its transitive dependents b and c into scope"
    );

    let from_c = expansion_for(&root, &roots(&["c/"]));
    assert_eq!(from_c.status(), PathDependencyGraphStatus::Complete);
    assert!(
        from_c.into_dependent_package_roots().is_empty(),
        "nothing depends on c, so expanding from c must add nothing"
    );

    let from_a_and_d = expansion_for(&root, &roots(&["a/", "d/"]));
    assert_eq!(
        from_a_and_d.into_dependent_package_roots(),
        roots(&["b/", "c/"]),
        "the unrelated crate d must stay out of the expansion"
    );

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// Changed roots with no manifest node (an unknown package root, a root
/// whose crate has no path edges) expand to nothing without inventing
/// scope; an empty changed set is an empty expansion.
#[test]
fn expansion_adds_nothing_for_unmapped_or_empty_changed_roots() -> Result<(), String> {
    let root = unique_dir("expansion-unmapped");
    let _ = std::fs::remove_dir_all(&root);
    chain_workspace(&root)?;

    let unknown = expansion_for(&root, &roots(&["crates/ghost/"]));
    assert_eq!(unknown.status(), PathDependencyGraphStatus::Complete);
    assert!(unknown.into_dependent_package_roots().is_empty());

    let isolated = expansion_for(&root, &roots(&["d/"]));
    assert!(
        isolated.into_dependent_package_roots().is_empty(),
        "d participates in no path edge, so it has no dependents to add"
    );

    let empty = expansion_for(&root, &BTreeSet::new());
    assert_eq!(empty.status(), PathDependencyGraphStatus::Complete);
    assert!(empty.into_dependent_package_roots().is_empty());

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// Honesty: an absent manifest scan must disclose that the expansion did
/// not run, and a partial edge inventory must disclose that dependents
/// may be missing. Neither state may read as a complete reach.
#[test]
fn expansion_discloses_limited_and_unavailable_graph_states() -> Result<(), String> {
    let missing_root = unique_dir("expansion-missing");
    let _ = std::fs::remove_dir_all(&missing_root);
    let missing = expansion_for(&missing_root, &roots(&["a/"]));
    assert_eq!(missing.status(), PathDependencyGraphStatus::Unavailable);
    let unavailable_disclosure = missing
        .scope_disclosure()
        .ok_or_else(|| "an unavailable graph must disclose the scope boundary".to_string())?;
    assert!(
        missing.into_dependent_package_roots().is_empty(),
        "an unavailable graph must not fabricate reach"
    );
    for needle in [
        "unavailable",
        "expansion did not run",
        "stays the changed packages",
    ] {
        assert!(
            unavailable_disclosure.contains(needle),
            "disclosure must name `{needle}`: {unavailable_disclosure}"
        );
    }

    let limited_root = unique_dir("expansion-limited");
    let _ = std::fs::remove_dir_all(&limited_root);
    write_manifest(&limited_root, "Cargo.toml", "[package\nname = \"broken\"\n")?;
    chain_dependents_under_broken_root(&limited_root)?;
    let limited = expansion_for(&limited_root, &roots(&["a/"]));
    assert_eq!(limited.status(), PathDependencyGraphStatus::Limited);
    let limited_disclosure = limited
        .scope_disclosure()
        .ok_or_else(|| "a limited graph must disclose the partial inventory".to_string())?;
    assert_eq!(
        limited.into_dependent_package_roots(),
        roots(&["b/"]),
        "the connected edge still participates under a limited inventory"
    );
    assert!(
        limited_disclosure.contains("limited") && limited_disclosure.contains("partial"),
        "disclosure must name the limited partial inventory: {limited_disclosure}"
    );

    let _ = std::fs::remove_dir_all(&missing_root);
    let _ = std::fs::remove_dir_all(&limited_root);
    Ok(())
}

/// #10182: the typed twin of the stderr disclosure exists exactly when
/// the disclosure does, and names the right state and a next step.
#[test]
fn scope_limitation_is_typed_for_limited_and_unavailable_only() -> Result<(), String> {
    let missing_root = unique_dir("limitation-missing");
    let _ = std::fs::remove_dir_all(&missing_root);
    let unavailable = expansion_for(&missing_root, &roots(&["a/"]))
        .scope_limitation()?
        .ok_or_else(|| "unavailable must be a limitation".to_string())?;
    let detail = unavailable.bounded_detail.unwrap_or_default();
    assert!(detail.contains("unavailable") && !detail.contains("is limited"));
    assert!(unavailable.recovery.detail.contains("workspace root"));

    let limited_root = unique_dir("limitation-limited");
    let _ = std::fs::remove_dir_all(&limited_root);
    write_manifest(&limited_root, "Cargo.toml", "[package\nname = \"broken\"\n")?;
    chain_dependents_under_broken_root(&limited_root)?;
    let limited = expansion_for(&limited_root, &roots(&["a/"]))
        .scope_limitation()?
        .ok_or_else(|| "limited must be a limitation".to_string())?;
    let detail = limited.bounded_detail.unwrap_or_default();
    assert!(detail.contains("is limited") && !detail.contains("unavailable"));
    assert!(limited.recovery.detail.contains("fails to parse"));
    assert!(limited.recovery.detail.contains("does not follow"));

    let complete_root = unique_dir("limitation-complete");
    let _ = std::fs::remove_dir_all(&complete_root);
    chain_dependents_under_broken_root(&complete_root)?;
    write_manifest(
        &complete_root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"a\", \"b\"]\n",
    )?;
    let complete = expansion_for(&complete_root, &roots(&["a/"]));
    assert_eq!(complete.status(), PathDependencyGraphStatus::Complete);
    assert_eq!(complete.scope_limitation()?, None);

    let _ = std::fs::remove_dir_all(&missing_root);
    let _ = std::fs::remove_dir_all(&limited_root);
    let _ = std::fs::remove_dir_all(&complete_root);
    Ok(())
}

/// Under a root whose own manifest is unparsed, the a -> b edge between
/// member manifests still resolves: b depends on a.
fn chain_dependents_under_broken_root(root: &Path) -> Result<(), String> {
    write_manifest(
        root,
        "a/Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        root,
        "b/Cargo.toml",
        "[package]\nname = \"b\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\na = { path = \"../a\" }\n",
    )
}

/// Identity mapping between `package_root` shapes and adjacency manifest
/// nodes round-trips, and an unmappable node fails closed to a root that
/// matches nothing.
#[test]
fn package_root_and_manifest_identities_round_trip() {
    assert_eq!(manifest_of_package_root(""), "Cargo.toml");
    assert_eq!(manifest_of_package_root("crates/b/"), "crates/b/Cargo.toml");
    assert_eq!(package_root_of_manifest("Cargo.toml"), "");
    assert_eq!(package_root_of_manifest("crates/b/Cargo.toml"), "crates/b/");
    assert_eq!(
        package_root_of_manifest("not-a-manifest"),
        "not-a-manifest",
        "an unmappable node keeps its identity and matches no package root"
    );
}

/// #3616 review fix 1: a crate whose package uses custom Cargo target
/// paths (`[lib] path = "lib/core.rs"`, `[[bin]] path = "bin/tool.rs"`)
/// matches no layout heuristic, so its changed files carry no package
/// root. The manifest-inventory attribution must place them with the
/// nearest discovered manifest directory (longest prefix) so their
/// dependents still expand, while the heuristic fast path stays
/// untouched.
#[test]
fn expansion_attributes_custom_target_files_via_the_manifest_inventory() -> Result<(), String> {
    let root = unique_dir("expansion-custom-target");
    let _ = std::fs::remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"t\", \"u\", \"t/inner\"]\n",
    )?;
    write_manifest(
        &root,
        "t/Cargo.toml",
        "[package]\nname = \"t\"\nversion = \"0.1.0\"\n\n\
             [lib]\npath = \"lib/core.rs\"\n\n\
             [[bin]]\nname = \"t-tool\"\npath = \"bin/tool.rs\"\n",
    )?;
    write_manifest(
        &root,
        "t/inner/Cargo.toml",
        "[package]\nname = \"t_inner\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        &root,
        "u/Cargo.toml",
        "[package]\nname = \"u\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nt = { path = \"../t\" }\n",
    )?;

    // Custom-target files of t: no heuristic root, attributed to "t/"
    // by longest prefix, whose dependent u expands.
    let custom = reverse_dependent_scope_expansion(
        &root,
        &BTreeSet::new(),
        &roots(&["t/lib/core.rs", "t/bin/tool.rs"]),
    );
    assert_eq!(custom.status(), PathDependencyGraphStatus::Complete);
    assert_eq!(custom.scope_disclosure(), None);
    assert_eq!(
        custom.into_dependent_package_roots(),
        roots(&["u/"]),
        "the custom-target crate's dependents must expand"
    );

    // Longest-prefix discrimination: a custom target inside the nested
    // t/inner package attributes to "t/inner/", whose dependents are
    // none — not to "t/", which would have pulled u in.
    let nested = reverse_dependent_scope_expansion(
        &root,
        &BTreeSet::new(),
        &roots(&["t/inner/lib/core.rs"]),
    );
    assert!(
        nested.into_dependent_package_roots().is_empty(),
        "the nested package owns the file; t's dependent must not expand"
    );

    // A file under no manifest directory other than the scan root
    // attributes to the root manifest prefix.
    let root_level =
        reverse_dependent_scope_expansion(&root, &BTreeSet::new(), &roots(&["bin/root.rs"]));
    assert!(
        root_level.into_dependent_package_roots().is_empty(),
        "the root manifest is not a graph node, so attribution adds a seed but no reach"
    );

    // The heuristic fast path is unchanged on the same workspace.
    let heuristic = expansion_for(&root, &roots(&["t/"]));
    assert_eq!(
        heuristic.into_dependent_package_roots(),
        roots(&["u/"]),
        "heuristic seeds must keep their existing behavior"
    );

    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// #3616 review fix 2: when a diff deletes or renames a dependency
/// directory, the declaring manifest's edge is `TargetMissing` and stays
/// disconnected, but the declarer is still a real declared dependent of
/// the identity it named. The declared-target index (every captured edge
/// with a lexical identity, resolution regardless) must reach it. One
/// hop only: no walk runs through a broken edge.
#[test]
fn expansion_reaches_declared_dependents_when_the_dependency_target_is_missing() {
    let edges = vec![
        edge_from_manifest(
            "b/Cargo.toml",
            PathDependencyResolution::TargetMissing,
            Some("a"),
        ),
        edge_from_manifest(
            "c/Cargo.toml",
            PathDependencyResolution::Resolved,
            Some("b"),
        ),
        edge_from_manifest(
            "s/Cargo.toml",
            PathDependencyResolution::ResolvedOutsideWorkspace,
            Some("../outside"),
        ),
    ];
    let provenance = WorkspaceGraphProvenance {
        package_graph_status: "complete".to_string(),
        path_dependency_edges: edges,
        path_dependency_limitations: Vec::new(),
        ..WorkspaceGraphProvenance::default()
    };
    let inventory = vec!["a/".to_string(), "b/".to_string(), "c/".to_string()];

    // The connected adjacency has no a -> dependent edge (TargetMissing
    // is disconnected), so only the declared-target index reaches b.
    let from_deleted =
        expansion_from_provenance(&provenance, &inventory, &roots(&["a/"]), &BTreeSet::new());
    assert_eq!(from_deleted.status(), PathDependencyGraphStatus::Complete);
    assert_eq!(from_deleted.scope_disclosure(), None);
    assert_eq!(
        from_deleted.into_dependent_package_roots(),
        roots(&["b/"]),
        "the declarer of the missing target is a real declared dependent"
    );

    // A connected changed package unions its walk reach with its
    // declared dependents without duplication.
    let from_b =
        expansion_from_provenance(&provenance, &inventory, &roots(&["b/"]), &BTreeSet::new());
    assert_eq!(
        from_b.into_dependent_package_roots(),
        roots(&["c/"]),
        "the walk and the declared index agree on c"
    );

    // An outside-root lexical identity can never match an in-workspace
    // changed manifest, so the outside edge stays out.
    let from_outside = expansion_from_provenance(
        &provenance,
        &inventory,
        &roots(&["outside/"]),
        &BTreeSet::new(),
    );
    assert!(
        from_outside.into_dependent_package_roots().is_empty(),
        "an outside-workspace declared identity must not match an in-root seed"
    );

    // The declared index matches by identity alone: a seed whose
    // manifest is absent from the inventory still reaches its
    // declarers, but nothing declares `ghost` here.
    let from_ghost = expansion_from_provenance(
        &provenance,
        &inventory,
        &roots(&["ghost/"]),
        &BTreeSet::new(),
    );
    assert!(
        from_ghost.into_dependent_package_roots().is_empty(),
        "no edge declared ghost, so nothing expands"
    );
}

fn edge_from_manifest(
    from_manifest: &str,
    resolution: PathDependencyResolution,
    resolved_path: Option<&str>,
) -> PathDependencyEdge {
    PathDependencyEdge {
        from_manifest: from_manifest.to_string(),
        section: PathDependencySection::Dependencies,
        target: None,
        dependency_name: "dep".to_string(),
        declared_path: Some("../dep".to_string()),
        resolved_path: resolved_path.map(str::to_string),
        resolution,
        source: PathDependencySource::Package,
    }
}
