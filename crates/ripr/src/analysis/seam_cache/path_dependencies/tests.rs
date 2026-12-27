#![cfg(not(ripr_lib_test_skip = "analysis::seam_cache"))]
use super::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn ignore_remove_dir_all(path: &Path) {
    if let Ok(()) = std::fs::remove_dir_all(path) {}
}

/// Tiny non-crypto unique-ish suffix for tempdir naming. Avoids
/// depending on `tempfile` and avoids tests racing each other when
/// run with `--test-threads`.
fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{:x}", std::process::id(), nanos)
}

fn isolated_dir(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ripr-path-deps-{label}-{}", uuid_like()))
}

fn write_manifest(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {}: {err}", parent.display()))?;
    }
    std::fs::write(&path, text).map_err(|err| format!("write {}: {err}", path.display()))
}

#[test]
fn graph_provenance_reports_local_package_and_feature_facts_without_network() -> Result<(), String>
{
    let root = isolated_dir("graph-provenance");
    ignore_remove_dir_all(&root);
    std::fs::create_dir_all(root.join("crates/app"))
        .map_err(|err| format!("create workspace: {err}"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/app\"]\n",
    )
    .map_err(|err| format!("write root manifest: {err}"))?;
    std::fs::write(
        root.join("crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[features]\ndefault = []\nfast = []\n",
    )
    .map_err(|err| format!("write member manifest: {err}"))?;

    let first = workspace_graph_provenance(&root);
    assert_eq!(first.package_graph_status, "complete");
    assert_eq!(first.feature_graph_status, "complete");
    assert!(first.package_graph_hash.is_some());
    assert!(first.feature_graph_hash.is_some());
    assert_eq!(first.external_dependency_graph_status, "unavailable");
    assert!(
        first
            .external_dependency_graph_detail
            .contains("no network")
    );

    std::fs::write(
        root.join("crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[features]\ndefault = []\nslow = []\n",
    )
    .map_err(|err| format!("change feature manifest: {err}"))?;
    let second = workspace_graph_provenance(&root);
    assert_ne!(first.feature_graph_hash, second.feature_graph_hash);
    assert_eq!(first.package_graph_hash, second.package_graph_hash);

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn graph_provenance_names_unavailable_or_malformed_manifests() -> Result<(), String> {
    let root = isolated_dir("graph-provenance-limited");
    ignore_remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|err| format!("create workspace: {err}"))?;
    let missing = workspace_graph_provenance(&root);
    assert_eq!(missing.package_graph_status, "unavailable");
    assert_eq!(missing.feature_graph_status, "unavailable");

    std::fs::write(root.join("Cargo.toml"), "[package\nname = \"broken\"\n")
        .map_err(|err| format!("write malformed manifest: {err}"))?;
    let malformed = workspace_graph_provenance(&root);
    assert_eq!(malformed.package_graph_status, "unavailable");
    assert_eq!(malformed.feature_graph_status, "limited");
    assert!(malformed.package_graph_detail.is_some());
    assert!(malformed.feature_graph_detail.is_some());

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn resolve_repo_relative_normalizes_lexically() {
    assert_eq!(
        resolve_repo_relative("crates/app", "../shared"),
        ("crates/shared".to_string(), false)
    );
    assert_eq!(
        resolve_repo_relative("crates/app", "../../../outside"),
        ("../outside".to_string(), true)
    );
    assert_eq!(
        resolve_repo_relative("", "a/./b/../c"),
        ("a/c".to_string(), false)
    );
    assert_eq!(resolve_repo_relative("a", ".."), (String::new(), false));
    assert_eq!(
        resolve_repo_relative("", "../../deep"),
        ("../../deep".to_string(), true)
    );
}

#[test]
fn path_dependency_edges_capture_package_dev_and_build_sections() -> Result<(), String> {
    let root = isolated_dir("path-dep-sections");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\"]\n",
    )?;
    write_manifest(
        &root,
        "crates/shared/Cargo.toml",
        "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nshared = { path = \"../shared\" }\n\n\
             [dev-dependencies]\ndevhelper = { path = \"../shared\" }\n\n\
             [build-dependencies]\nbuildtool = { path = \"../shared\" }\n",
    )?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(edges.len(), 3, "expected one edge per section: {edges:?}");
    // Sorted: Dependencies < DevDependencies < BuildDependencies.
    assert_eq!(edges[0].section, PathDependencySection::Dependencies);
    assert_eq!(edges[0].dependency_name, "shared");
    assert_eq!(edges[1].section, PathDependencySection::DevDependencies);
    assert_eq!(edges[1].dependency_name, "devhelper");
    assert_eq!(edges[2].section, PathDependencySection::BuildDependencies);
    assert_eq!(edges[2].dependency_name, "buildtool");
    for edge in edges {
        assert_eq!(edge.from_manifest, "crates/app/Cargo.toml");
        assert_eq!(edge.target, None);
        assert_eq!(edge.declared_path.as_deref(), Some("../shared"));
        assert_eq!(edge.resolved_path.as_deref(), Some("crates/shared"));
        assert_eq!(edge.resolution, PathDependencyResolution::Resolved);
        assert_eq!(edge.source, PathDependencySource::Package);
    }
    assert!(provenance.path_dependency_limitations.is_empty());

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_dependency_edges_resolve_workspace_inherited_dependencies() -> Result<(), String> {
    let root = isolated_dir("path-dep-workspace-inherit");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\"]\n\n\
             [workspace.dependencies]\nshared = { path = \"crates/shared\" }\nregistry = \"1.0\"\n",
    )?;
    write_manifest(
        &root,
        "crates/shared/Cargo.toml",
        "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nshared = { workspace = true }\n\
             unknown = { workspace = true }\nregistry = { workspace = true }\n",
    )?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(
        edges.len(),
        2,
        "workspace-inherited path dep plus one unresolved inheritance: {edges:?}"
    );
    // Sorted by dependency_name: "shared" < "unknown".
    let inherited = &edges[0];
    assert_eq!(inherited.dependency_name, "shared");
    assert_eq!(inherited.source, PathDependencySource::WorkspaceInherited);
    // Workspace dependency paths resolve relative to the workspace root.
    assert_eq!(inherited.declared_path.as_deref(), Some("crates/shared"));
    assert_eq!(inherited.resolved_path.as_deref(), Some("crates/shared"));
    assert_eq!(inherited.resolution, PathDependencyResolution::Resolved);

    let unresolved = &edges[1];
    assert_eq!(unresolved.dependency_name, "unknown");
    assert_eq!(
        unresolved.resolution,
        PathDependencyResolution::UnresolvedWorkspaceInheritance
    );
    assert_eq!(unresolved.declared_path, None);
    assert_eq!(unresolved.resolved_path, None);

    // `registry` inherits a version-only workspace entry: a registry
    // inheritance, not a path edge.
    assert!(edges.iter().all(|edge| edge.dependency_name != "registry"));

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn workspace_dependency_path_stops_at_nearest_workspace_authority() {
    let tables = vec![
        (
            String::new(),
            vec![(String::from("shared"), Some(String::from("shared")))],
        ),
        (String::from("crates/inner"), Vec::new()),
    ];
    assert_eq!(
        workspace_dependency_path(&tables, "crates/inner/member", "shared"),
        None,
        "an inner workspace without the entry must not inherit from an outer workspace"
    );
}

#[test]
fn path_dependency_edges_capture_target_specific_sections() -> Result<(), String> {
    let root = isolated_dir("path-dep-target-specific");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\"]\n",
    )?;
    write_manifest(
        &root,
        "crates/shared/Cargo.toml",
        "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [target.'cfg(windows)'.dependencies]\nwindep = { path = \"../shared\" }\n\n\
             [target.x86_64-unknown-linux-gnu.build-dependencies]\nlinuxbuild = { path = \"../shared\" }\n",
    )?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(edges.len(), 2, "one edge per target table: {edges:?}");
    // Sorted by target text: "cfg(windows)" < "x86_64-...".
    assert_eq!(edges[0].target.as_deref(), Some("cfg(windows)"));
    assert_eq!(edges[0].section, PathDependencySection::Dependencies);
    assert_eq!(edges[0].dependency_name, "windep");
    assert_eq!(edges[1].target.as_deref(), Some("x86_64-unknown-linux-gnu"));
    assert_eq!(edges[1].section, PathDependencySection::BuildDependencies);
    assert_eq!(edges[1].dependency_name, "linuxbuild");
    for edge in edges {
        assert_eq!(edge.resolved_path.as_deref(), Some("crates/shared"));
        assert_eq!(edge.resolution, PathDependencyResolution::Resolved);
    }

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_dependency_edges_keep_governed_forms_distinct_and_deterministic() -> Result<(), String> {
    let root = isolated_dir("path-dep-governed-forms");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\"]\n\n\
             [workspace.dependencies]\nshared = { path = \"crates/shared\" }\n",
    )?;
    write_manifest(
        &root,
        "crates/shared/Cargo.toml",
        "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nshared = { path = \"../shared\" }\n\n\
             [dev-dependencies]\nshared = { workspace = true }\n",
    )?;

    let first = workspace_graph_provenance(&root);
    let second = workspace_graph_provenance(&root);
    assert_eq!(
        first.path_dependency_edges, second.path_dependency_edges,
        "edge capture must be deterministic across runs"
    );
    let edges = &first.path_dependency_edges;
    assert_eq!(
        edges.len(),
        2,
        "the same dep under two governed forms is two distinct edges, not a dedup: {edges:?}"
    );
    let mut sorted = edges.clone();
    sorted.sort();
    assert_eq!(*edges, sorted, "edges must be emitted fully sorted");
    // The direct package declaration and the workspace-inherited form
    // stay distinct records with their own sources.
    assert_eq!(edges[0].section, PathDependencySection::Dependencies);
    assert_eq!(edges[0].source, PathDependencySource::Package);
    assert_eq!(edges[1].section, PathDependencySection::DevDependencies);
    assert_eq!(edges[1].source, PathDependencySource::WorkspaceInherited);

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_dependency_edges_normalize_separators_spaces_and_non_ascii() -> Result<(), String> {
    let root = isolated_dir("path-dep-portable-identity");
    ignore_remove_dir_all(&root);
    write_manifest(&root, "Cargo.toml", "[workspace]\nmembers = []\n")?;
    write_manifest(
        &root,
        "crates/shared/Cargo.toml",
        "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
    )?;
    // Directory with spaces and non-ASCII; one dep spells its path with a
    // Windows-style separator (TOML `\\` decodes to a single `\`), which
    // the portable identity normalizes to `/`.
    write_manifest(
        &root,
        "crates/mý äpp/Cargo.toml",
        "[package]\nname = \"my-app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nplain = { path = \"../shared\" }\n\
             winstyle = { path = \"..\\\\shared\" }\n",
    )?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(edges.len(), 2, "{edges:?}");
    for edge in edges {
        assert_eq!(edge.from_manifest, "crates/mý äpp/Cargo.toml");
    }
    // Cargo uses host path semantics: a backslash is a separator on
    // Windows but a legal filename character on Unix.
    #[cfg(windows)]
    for edge in edges {
        assert_eq!(edge.resolved_path.as_deref(), Some("crates/shared"));
        assert_eq!(edge.resolution, PathDependencyResolution::Resolved);
    }
    #[cfg(not(windows))]
    {
        assert_eq!(edges[0].resolved_path.as_deref(), Some("crates/shared"));
        assert_eq!(edges[0].resolution, PathDependencyResolution::Resolved);
        assert_eq!(
            edges[1].resolved_path.as_deref(),
            Some("crates/mý äpp/..\\shared")
        );
        assert_eq!(edges[1].resolution, PathDependencyResolution::TargetMissing);
    }
    // Sorted by dependency_name: "plain" < "winstyle".
    assert_eq!(edges[0].declared_path.as_deref(), Some("../shared"));
    assert_eq!(edges[1].declared_path.as_deref(), Some("..\\shared"));

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_dependency_edge_to_manifest_less_directory_is_target_missing() -> Result<(), String> {
    // A bare directory cannot satisfy a Cargo path dependency: the
    // producer classifies it TargetMissing so it never becomes a
    // manifest node downstream (#3613 review).
    let root = isolated_dir("path-dep-manifest-less-target");
    ignore_remove_dir_all(&root);
    write_manifest(&root, "Cargo.toml", "[workspace]\nmembers = []\n")?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nempty = { path = \"../empty-dep\" }\n",
    )?;
    std::fs::create_dir_all(root.join("crates/empty-dep")).map_err(|err| err.to_string())?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(edges.len(), 1, "{edges:?}");
    assert_eq!(
        edges[0].resolution,
        PathDependencyResolution::TargetMissing,
        "a directory without Cargo.toml must not count as resolved: {edges:?}"
    );

    ignore_remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
#[test]
fn path_dependency_helpers_preserve_unix_colons_and_backslashes() {
    assert!(!is_absolute_declared_path("a:b"));
    assert!(!is_absolute_declared_path(r"..\shared"));
    assert_eq!(
        resolve_repo_relative("crates/app", r"..\shared"),
        ("crates/app/..\\shared".to_string(), false)
    );
}

#[test]
fn path_dependency_edges_keep_absolute_paths_explicit() -> Result<(), String> {
    let root = isolated_dir("path-dep-absolute");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\"]\n",
    )?;
    let windows_path = format!("{}:/shared", 'C');
    let manifest = format!(
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nposix = {{ path = \"/opt/shared\" }}\n             windows = {{ path = \"{windows_path}\" }}\n",
    );
    write_manifest(&root, "crates/app/Cargo.toml", &manifest)?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(edges.len(), 2, "{edges:?}");
    assert_eq!(edges[0].dependency_name, "posix");
    assert_eq!(edges[1].dependency_name, "windows");
    assert_eq!(
        edges[0].resolution,
        PathDependencyResolution::UnsupportedAbsolutePath,
        "POSIX absolute paths are absolute on every host"
    );
    assert_eq!(edges[0].resolved_path, None);
    assert_eq!(edges[0].declared_path.as_deref(), Some("/opt/shared"));
    #[cfg(windows)]
    {
        assert_eq!(
            edges[1].resolution,
            PathDependencyResolution::UnsupportedAbsolutePath,
            "drive-rooted paths are absolute on Windows"
        );
        assert_eq!(edges[1].resolved_path, None);
    }
    #[cfg(unix)]
    {
        assert_eq!(
            edges[1].resolution,
            PathDependencyResolution::TargetMissing,
            "a drive-prefixed path is relative on Unix"
        );
        let unix_resolved = format!("crates/app/{windows_path}");
        assert_eq!(
            edges[1].resolved_path.as_deref(),
            Some(unix_resolved.as_str())
        );
    }
    assert_eq!(
        edges[1].declared_path.as_deref(),
        Some(windows_path.as_str())
    );

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_dependency_edges_mark_outside_workspace_and_missing_targets() -> Result<(), String> {
    let root = isolated_dir("path-dep-resolution-status");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\"]\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nghost = { path = \"../ghost\" }\noutside = { path = \"../../../outside\" }\n",
    )?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(edges.len(), 2, "{edges:?}");
    // Sorted by dependency_name: "ghost" < "outside".
    assert_eq!(edges[0].dependency_name, "ghost");
    assert_eq!(edges[0].resolved_path.as_deref(), Some("crates/ghost"));
    assert_eq!(edges[0].resolution, PathDependencyResolution::TargetMissing);
    assert_eq!(edges[1].dependency_name, "outside");
    assert_eq!(edges[1].resolved_path.as_deref(), Some("../outside"));
    assert_eq!(
        edges[1].resolution,
        PathDependencyResolution::ResolvedOutsideWorkspace
    );

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_dependency_edges_preserve_cycles() -> Result<(), String> {
    let root = isolated_dir("path-dep-cycle");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\n",
    )?;
    write_manifest(
        &root,
        "crates/a/Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nb = { path = \"../b\" }\n",
    )?;
    write_manifest(
        &root,
        "crates/b/Cargo.toml",
        "[package]\nname = \"b\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\na = { path = \"../a\" }\n",
    )?;

    let edges = workspace_graph_provenance(&root).path_dependency_edges;
    assert_eq!(edges.len(), 2, "{edges:?}");
    assert_eq!(edges[0].from_manifest, "crates/a/Cargo.toml");
    assert_eq!(edges[0].dependency_name, "b");
    assert_eq!(edges[1].from_manifest, "crates/b/Cargo.toml");
    assert_eq!(edges[1].dependency_name, "a");
    assert!(edges.iter().all(|edge| {
        edge.resolution == PathDependencyResolution::Resolved && edge.resolved_path.is_some()
    }));

    ignore_remove_dir_all(&root);
    Ok(())
}

// APFS and HFS+ refuse a file name that is not valid UTF-8 (EILSEQ,
// #16104), so the stimulus cannot exist on an Apple host.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn path_dependency_edges_skip_non_utf8_manifest_with_explicit_limitation() -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let root = isolated_dir("path-dep-non-utf8");
    ignore_remove_dir_all(&root);
    write_manifest(&root, "Cargo.toml", "[workspace]\nmembers = []\n")?;
    let bad_dir = root.join(std::ffi::OsStr::from_bytes(b"bad\xffdir"));
    std::fs::create_dir_all(&bad_dir).map_err(|err| format!("create bad dir: {err}"))?;
    // The `[workspace]` table also exercises the authority-extraction
    // boundary: a non-UTF-8 workspace root is not an inheritance
    // authority either.
    std::fs::write(
        bad_dir.join("Cargo.toml"),
        "[workspace]\nmembers = []\n\n\
             [package]\nname = \"bad\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nshared = { path = \"../shared\" }\n",
    )
    .map_err(|err| format!("write bad manifest: {err}"))?;

    let provenance = workspace_graph_provenance(&root);
    assert!(
        provenance.path_dependency_edges.is_empty(),
        "a non-UTF-8 manifest path must not contribute lossy edges: {:?}",
        provenance.path_dependency_edges
    );
    assert_eq!(
        provenance.path_dependency_limitations.len(),
        1,
        "the capture gap must be an explicit limitation: {:?}",
        provenance.path_dependency_limitations
    );
    let limitation = &provenance.path_dependency_limitations[0];
    assert_eq!(
        limitation.kind,
        PathDependencyLimitationKind::NonUtf8ManifestPath
    );
    assert!(limitation.manifest.is_empty());
    assert!(limitation.detail.contains("non-UTF-8"));

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn package_graph_hash_excludes_path_dependency_edges() -> Result<(), String> {
    let root = isolated_dir("path-dep-hash-exclusion");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\"]\n",
    )?;
    for member in ["a", "b"] {
        write_manifest(
            &root,
            &format!("crates/{member}/Cargo.toml"),
            &format!("[package]\nname = \"{member}\"\nversion = \"0.1.0\"\n"),
        )?;
    }
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nshared = { path = \"../a\" }\n",
    )?;

    let first = workspace_graph_provenance(&root);
    assert_eq!(first.path_dependency_edges.len(), 1);
    assert_eq!(
        first.path_dependency_edges[0].resolved_path.as_deref(),
        Some("crates/a")
    );

    // Changing only the path value (same dep name) must change the edges
    // but not the package graph hash: the field is additive and excluded.
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nshared = { path = \"../b\" }\n",
    )?;
    let second = workspace_graph_provenance(&root);
    assert_eq!(
        first.package_graph_hash, second.package_graph_hash,
        "path-dependency edges must not feed package_graph_hash"
    );
    assert_ne!(first.path_dependency_edges, second.path_dependency_edges);

    // A target-specific path dep is likewise excluded from hash inputs.
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nshared = { path = \"../b\" }\n\n\
             [target.'cfg(unix)'.dependencies]\nextra = { path = \"../a\" }\n",
    )?;
    let third = workspace_graph_provenance(&root);
    assert_eq!(second.package_graph_hash, third.package_graph_hash);
    assert_eq!(third.path_dependency_edges.len(), 2);

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn unparsed_manifest_outside_every_member_pattern_is_not_a_limitation() -> Result<(), String> {
    let root = isolated_dir("path-dep-unparsed-outside");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(&root, "tests/fixture/in/Cargo.toml", "[package\nname = ")?;

    let provenance = workspace_graph_provenance(&root);
    assert!(
        provenance.path_dependency_limitations.is_empty(),
        "a fixture manifest outside every member pattern is outside the graph: {:?}",
        provenance.path_dependency_limitations
    );

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn unparsed_manifest_that_may_be_in_the_graph_stays_a_limitation() -> Result<(), String> {
    let root = isolated_dir("path-dep-unparsed-inside");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n",
    )?;
    // Selected by `crates/*`.
    write_manifest(&root, "crates/broken/Cargo.toml", "[package\nname = ")?;
    // Reached by a path dependency of a parsed member.
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nvendored = { path = \"../../vendor/dep\" }\n",
    )?;
    write_manifest(&root, "vendor/dep/Cargo.toml", "[package\nname = ")?;

    let provenance = workspace_graph_provenance(&root);
    let manifests: Vec<&str> = provenance
        .path_dependency_limitations
        .iter()
        .map(|limitation| limitation.manifest.as_str())
        .collect();
    assert_eq!(
        manifests,
        vec!["crates/broken/Cargo.toml", "vendor/dep/Cargo.toml"]
    );

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn unparsed_manifest_stays_a_limitation_when_any_boundary_is_unproven() -> Result<(), String> {
    let root = isolated_dir("path-dep-unparsed-unproven");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n\n\
             [patch.crates-io]\npatched = { path = \"vendor/patched\" }\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
    )?;
    // Nested workspace that selects `m` although the root does not.
    write_manifest(
        &root,
        "tools/ws/Cargo.toml",
        "[workspace]\nmembers = [\"m\"]\n",
    )?;
    write_manifest(&root, "tools/ws/m/Cargo.toml", "[package\nname = ")?;
    // `[patch]` target.
    write_manifest(&root, "vendor/patched/Cargo.toml", "[package\nname = ")?;
    // Unparsed manifest that may itself be a workspace root.
    write_manifest(&root, "sub/Cargo.toml", "[workspace\nmembers = ")?;
    write_manifest(
        &root,
        "sub/inner/Cargo.toml",
        "[package]\nname = \"inner\"\nversion = \"0.1.0\"\n",
    )?;
    let provenance = workspace_graph_provenance(&root);
    let manifests: Vec<&str> = provenance
        .path_dependency_limitations
        .iter()
        .map(|limitation| limitation.manifest.as_str())
        .collect();
    assert_eq!(
        manifests,
        vec![
            "sub/Cargo.toml",
            "tools/ws/m/Cargo.toml",
            "vendor/patched/Cargo.toml"
        ]
    );

    ignore_remove_dir_all(&root);
    Ok(())
}

#[cfg(unix)]
#[test]
fn unparsed_manifest_reached_through_a_symlink_or_backslash_spelling_stays_a_limitation()
-> Result<(), String> {
    let root = isolated_dir("path-dep-unparsed-spellings");
    ignore_remove_dir_all(&root);
    write_manifest(&root, "Cargo.toml", "[workspace]\nmembers = [\"app\"]\n")?;
    write_manifest(
        &root,
        "app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nlinked = { path = \"../linked\" }\nodd = { path = \"../odd\\\\dir\" }\n",
    )?;
    write_manifest(&root, "vendor/bad/Cargo.toml", "[package\nname = ")?;
    write_manifest(&root, "odd/dir/Cargo.toml", "[package\nname = ")?;
    std::os::unix::fs::symlink(root.join("vendor/bad"), root.join("linked"))
        .map_err(|err| err.to_string())?;

    let provenance = workspace_graph_provenance(&root);
    let manifests: Vec<&str> = provenance
        .path_dependency_limitations
        .iter()
        .map(|limitation| limitation.manifest.as_str())
        .collect();
    assert_eq!(
        manifests,
        vec!["odd/dir/Cargo.toml", "vendor/bad/Cargo.toml"]
    );

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn unparsed_manifest_without_any_ancestor_workspace_stays_a_limitation() -> Result<(), String> {
    let root = isolated_dir("path-dep-unparsed-no-workspace");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(&root, "other/Cargo.toml", "[package\nname = ")?;

    let provenance = workspace_graph_provenance(&root);
    assert_eq!(provenance.path_dependency_limitations.len(), 1);

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn unparsed_manifest_is_kept_when_member_syntax_is_not_modeled() {
    for pattern in [
        "crates/**",
        "crates/[ab]*",
        "crates/?",
        "../x",
        "/abs",
        "",
        "./",
        "crates/./app",
        "c:crates",
    ] {
        assert_eq!(member_pattern_selects(pattern, "tests/fixture"), None);
    }
    assert_eq!(
        member_pattern_selects("crates/*", "tests/fixture"),
        Some(false)
    );
    assert_eq!(member_pattern_selects("crates/*", "crates/app"), Some(true));
    assert_eq!(
        member_pattern_selects("crates/a*p", "crates/app"),
        Some(true)
    );
    assert_eq!(
        member_pattern_selects("crates/*", "crates/a/b"),
        Some(false)
    );
    assert!(!segment_matches("a*b*c", "abxbd"));
    assert!(segment_matches("a*b*c", "axbyc"));
}

#[test]
fn path_dependency_edges_ignore_registry_string_and_table_forms() -> Result<(), String> {
    let root = isolated_dir("path-dep-registry-forms");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\"]\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\nstringdep = \"1.0\"\ntabledep = { version = \"1.0\", features = [\"x\"] }\n",
    )?;

    let provenance = workspace_graph_provenance(&root);
    assert!(
        provenance.path_dependency_edges.is_empty(),
        "registry declarations are outside the path-edge denominator: {:?}",
        provenance.path_dependency_edges
    );
    assert!(provenance.path_dependency_limitations.is_empty());

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_dependency_edges_workspace_inherited_boundary_statuses() -> Result<(), String> {
    let root = isolated_dir("path-dep-inherited-boundaries");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\"]\n\n\
             [workspace.dependencies]\n\
             abs = { path = \"/opt/shared\" }\n\
             outside = { path = \"../outside-ws\" }\n\
             ghost = { path = \"missing/dir\" }\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\n\
             abs = { workspace = true }\n\
             outside = { workspace = true }\n\
             ghost = { workspace = true }\n",
    )?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(edges.len(), 3, "{edges:?}");
    // Sorted by dependency_name: "abs" < "ghost" < "outside".
    assert_eq!(edges[0].dependency_name, "abs");
    assert_eq!(edges[0].declared_path.as_deref(), Some("/opt/shared"));
    assert_eq!(edges[0].resolved_path, None);
    assert_eq!(
        edges[0].resolution,
        PathDependencyResolution::UnsupportedAbsolutePath
    );
    assert_eq!(edges[1].dependency_name, "ghost");
    assert_eq!(edges[1].resolved_path.as_deref(), Some("missing/dir"));
    assert_eq!(edges[1].resolution, PathDependencyResolution::TargetMissing);
    assert_eq!(edges[2].dependency_name, "outside");
    assert_eq!(edges[2].resolved_path.as_deref(), Some("../outside-ws"));
    assert_eq!(
        edges[2].resolution,
        PathDependencyResolution::ResolvedOutsideWorkspace
    );
    for edge in edges {
        assert_eq!(edge.source, PathDependencySource::WorkspaceInherited);
    }
    assert!(provenance.path_dependency_limitations.is_empty());

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_dependency_edges_workspace_true_without_workspace_authority() -> Result<(), String> {
    let root = isolated_dir("path-dep-no-authority");
    ignore_remove_dir_all(&root);
    // No `[workspace]` table anywhere: the ancestor walk must terminate at
    // the scan root instead of fabricating an authority.
    write_manifest(
        &root,
        "Cargo.toml",
        "[package]\nname = \"solo\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\ndep = { workspace = true }\n",
    )?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(edges.len(), 1, "{edges:?}");
    assert_eq!(edges[0].dependency_name, "dep");
    assert_eq!(
        edges[0].resolution,
        PathDependencyResolution::UnresolvedWorkspaceInheritance
    );
    assert_eq!(edges[0].declared_path, None);
    assert_eq!(edges[0].resolved_path, None);
    assert!(provenance.path_dependency_limitations.is_empty());

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_dependency_edges_treat_path_plus_workspace_as_invalid() -> Result<(), String> {
    let root = isolated_dir("path-dep-invalid-declaration");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\"]\n\n\
             [workspace.dependencies]\nboth = { path = \"crates/shared\" }\n",
    )?;
    write_manifest(
        &root,
        "crates/shared/Cargo.toml",
        "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
    )?;
    // Cargo rejects `path` + `workspace = true` when the name is absent
    // from `[workspace.dependencies]` and ignores the member's own `path`
    // otherwise, so the explicit `path` must never win. `both` has a
    // workspace entry; `other` does not — both are invalid declarations.
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\n\
             both = { path = \"../shared\", workspace = true }\n\
             other = { path = \"../shared\", workspace = true }\n",
    )?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(edges.len(), 2, "{edges:?}");
    for edge in edges {
        assert_eq!(
            edge.resolution,
            PathDependencyResolution::InvalidDeclaration
        );
        assert_eq!(edge.resolved_path, None);
        assert_eq!(edge.declared_path.as_deref(), Some("../shared"));
        assert_eq!(edge.source, PathDependencySource::Package);
    }
    assert_eq!(edges[0].dependency_name, "both");
    assert_eq!(edges[1].dependency_name, "other");
    assert!(provenance.path_dependency_limitations.is_empty());

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_dependency_edges_flag_unfollowed_workspace_redirect() -> Result<(), String> {
    let root = isolated_dir("path-dep-workspace-redirect");
    ignore_remove_dir_all(&root);
    // The nearest ancestor workspace root has no `[workspace.dependencies]`
    // entry for `shared`; the redirect target does. Not following the
    // redirect must be a typed limitation, not a silent miss.
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\", \"crates/plain\"]\n",
    )?;
    write_manifest(
        &root,
        "other-root/Cargo.toml",
        "[workspace]\nmembers = []\n\n\
             [workspace.dependencies]\nshared = { path = \"other-shared\" }\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nworkspace = \"../../other-root\"\n\n\
             [dependencies]\nshared = { workspace = true }\n",
    )?;
    // A redirect without `workspace = true` dependencies is irrelevant to
    // the path-edge inventory and must not produce a limitation.
    write_manifest(
        &root,
        "crates/plain/Cargo.toml",
        "[package]\nname = \"plain\"\nversion = \"0.1.0\"\nworkspace = \"../..\"\n",
    )?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(edges.len(), 1, "{edges:?}");
    assert_eq!(edges[0].from_manifest, "crates/app/Cargo.toml");
    assert_eq!(edges[0].dependency_name, "shared");
    assert_eq!(
        edges[0].resolution,
        PathDependencyResolution::UnresolvedWorkspaceInheritance
    );

    let limitations = &provenance.path_dependency_limitations;
    assert_eq!(limitations.len(), 1, "{limitations:?}");
    assert_eq!(limitations[0].manifest, "crates/app/Cargo.toml");
    assert_eq!(
        limitations[0].kind,
        PathDependencyLimitationKind::UnfollowedWorkspaceRedirect
    );
    assert!(limitations[0].detail.contains("../../other-root"));

    ignore_remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_dependency_edges_cover_target_dev_dependencies_and_skip_malformed_target_tables()
-> Result<(), String> {
    let root = isolated_dir("path-dep-target-boundaries");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\"]\n",
    )?;
    write_manifest(
        &root,
        "crates/shared/Cargo.toml",
        "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [target.'cfg(unix)'.dev-dependencies]\ndevt = { path = \"../shared\" }\n\n\
             [target.'cfg(bogus)'.not-a-section]\nghost = { path = \"../shared\" }\n\n\
             [target.'cfg(plain)']\ndependencies = \"not-a-table\"\n\n\
             [target]\n'cfg(z)' = \"plain\"\n",
    )?;

    let provenance = workspace_graph_provenance(&root);
    let edges = &provenance.path_dependency_edges;
    assert_eq!(
        edges.len(),
        1,
        "only the governed target dev-dependency is an edge: {edges:?}"
    );
    assert_eq!(edges[0].dependency_name, "devt");
    assert_eq!(edges[0].section, PathDependencySection::DevDependencies);
    assert_eq!(edges[0].target.as_deref(), Some("cfg(unix)"));
    assert_eq!(edges[0].resolved_path.as_deref(), Some("crates/shared"));
    assert_eq!(edges[0].resolution, PathDependencyResolution::Resolved);
    assert!(provenance.path_dependency_limitations.is_empty());

    ignore_remove_dir_all(&root);
    Ok(())
}

/// Differential proof against Cargo itself (#3037): the resolver's typed
/// edge set for a synthetic workspace must agree with `cargo metadata`
/// on every supported path-dependency form. Fails closed when no `cargo`
/// binary is available, unless `RIPR_ALLOW_MISSING_CARGO` is set, which
/// skips the comparison.
#[test]
fn path_dependency_edges_match_cargo_metadata() -> Result<(), String> {
    let cargo_available = std::process::Command::new("cargo")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !cargo_available {
        // Fail closed: an unobserved differential must not report as a
        // pass with zero compared subjects. Environments that genuinely
        // lack a cargo binary opt out explicitly.
        if std::env::var_os("RIPR_ALLOW_MISSING_CARGO").is_none() {
            return Err(
                "cargo metadata differential not_run: no cargo binary available; set \
                     RIPR_ALLOW_MISSING_CARGO=1 to accept an unobserved differential"
                    .to_string(),
            );
        }
        eprintln!("skipping cargo metadata differential: cargo binary unavailable");
        return Ok(());
    }

    let root = isolated_dir("path-dep-cargo-differential");
    ignore_remove_dir_all(&root);
    write_manifest(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/app\", \"crates/shared\"]\n\n\
             [workspace.dependencies]\nwsdep = { path = \"crates/shared\" }\n",
    )?;
    write_manifest(
        &root,
        "crates/shared/Cargo.toml",
        "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
    )?;
    write_manifest(
        &root,
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [dependencies]\ndirect = { path = \"../shared\" }\nwsdep = { workspace = true }\n\n\
             [dev-dependencies]\ndevd = { path = \"../shared\" }\n\n\
             [build-dependencies]\nbuildd = { path = \"../shared\" }\n\n\
             [target.'cfg(unix)'.dependencies]\ntgt = { path = \"../shared\" }\n",
    )?;
    // `cargo metadata` requires each package to declare a target.
    for member in ["crates/app", "crates/shared"] {
        let src = root.join(member).join("src");
        std::fs::create_dir_all(&src).map_err(|err| format!("create {}: {err}", src.display()))?;
        std::fs::write(src.join("lib.rs"), "").map_err(|err| format!("write lib.rs: {err}"))?;
    }

    let output = std::process::Command::new("cargo")
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--offline",
        ])
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .output()
        .map_err(|err| format!("run cargo metadata: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("parse cargo metadata: {err}"))?;

    // Cargo's view: every `path` dependency of package `app`, keyed by the
    // manifest key (`rename` or name), with kind and target scope.
    let mut expected: BTreeSet<(String, String, Option<String>)> = BTreeSet::new();
    let mut expected_paths: Vec<(String, String)> = Vec::new();
    let packages = metadata
        .get("packages")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "cargo metadata has no packages array".to_string())?;
    let app = packages
        .iter()
        .find(|package| package.get("name").and_then(serde_json::Value::as_str) == Some("app"))
        .ok_or_else(|| "cargo metadata has no app package".to_string())?;
    let dependencies = app
        .get("dependencies")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "app package has no dependencies array".to_string())?;
    for dep in dependencies {
        let Some(path) = dep.get("path").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let name = dep
            .get("rename")
            .and_then(serde_json::Value::as_str)
            .or_else(|| dep.get("name").and_then(serde_json::Value::as_str))
            .ok_or_else(|| "dependency without a name".to_string())?;
        let kind = dep
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("normal")
            .to_string();
        let target = dep
            .get("target")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        expected.insert((name.to_string(), kind, target));
        expected_paths.push((name.to_string(), path.replace('\\', "/")));
    }
    assert_eq!(
        expected.len(),
        5,
        "the fixture must exercise all five supported forms: {expected:?}"
    );

    // The resolver's view for the same manifest.
    let provenance = workspace_graph_provenance(&root);
    let actual: BTreeSet<(String, String, Option<String>)> = provenance
        .path_dependency_edges
        .iter()
        .filter(|edge| edge.from_manifest == "crates/app/Cargo.toml")
        .map(|edge| {
            let kind = match edge.section {
                PathDependencySection::Dependencies => "normal",
                PathDependencySection::DevDependencies => "dev",
                PathDependencySection::BuildDependencies => "build",
            };
            (
                edge.dependency_name.clone(),
                kind.to_string(),
                edge.target.clone(),
            )
        })
        .collect();
    assert_eq!(
        actual, expected,
        "resolver edge set must agree with cargo metadata (name, kind, target)"
    );

    // Every edge Cargo reports must also agree on the resolved directory
    // identity and carry no capture limitation.
    for edge in &provenance.path_dependency_edges {
        assert_eq!(
            edge.resolution,
            PathDependencyResolution::Resolved,
            "{edge:?}"
        );
        let resolved = edge
            .resolved_path
            .as_deref()
            .ok_or_else(|| format!("edge without resolved path: {edge:?}"))?;
        let (_, cargo_path) = expected_paths
            .iter()
            .find(|(name, _)| name == &edge.dependency_name)
            .ok_or_else(|| format!("no cargo path for {}", edge.dependency_name))?;
        assert!(
            cargo_path == resolved || cargo_path.ends_with(&format!("/{resolved}")),
            "cargo path {cargo_path} must end with resolver identity {resolved}"
        );
    }
    assert!(provenance.path_dependency_limitations.is_empty());

    ignore_remove_dir_all(&root);
    Ok(())
}
