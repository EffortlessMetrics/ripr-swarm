#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;
use std::fs;

fn temp_dir(label: &str) -> PathBuf {
    let stamp = crate::testing::unique_temp_suffix();
    let dir = std::env::temp_dir().join(format!("ripr-tsconfig-{label}-{stamp}"));
    let _ = fs::create_dir_all(&dir);
    dir
}

fn write(dir: &Path, name: &str, content: &str) {
    if let Some(parent) = PathBuf::from(name).parent() {
        let _ = fs::create_dir_all(dir.join(parent));
    }
    let _ = fs::write(dir.join(name), content);
}

// ── cache_digest (#10943) ─────────────────────────────────────────────

#[test]
fn cache_digest_is_stable_across_clones_and_follows_the_package_table() {
    let root = temp_dir("digest-once");
    write(
        &root,
        "pkg/package.json",
        r#"{"name":"pkg-a","main":"src/a.ts"}"#,
    );
    write(&root, "pkg/src/a.ts", "export const a = 1;\n");
    let files = [PathBuf::from("pkg/src/a.ts")];
    let packages = super::super::workspace_packages::WorkspacePackages::discover(&root, &files);
    assert!(!packages.is_empty(), "fixture must discover its package");
    let computations = || DIGEST_COMPUTATIONS.with(|count| count.get());
    let map = TsAliasMap::workspace_packages_only(&root, packages.clone());
    let start = computations();
    let first = map.cache_digest();
    assert_eq!(computations(), start + 1, "first call renders the table");
    assert_eq!(map.cache_digest(), first);
    assert_eq!(
        map.clone().cache_digest(),
        first,
        "a clone keeps the digest"
    );
    assert_eq!(
        computations(),
        start + 1,
        "repeat and cloned calls must hit the memo, not re-render the table"
    );
    let empty = TsAliasMap::workspace_packages_only(&root, Default::default());
    let empty_digest = empty.cache_digest();
    assert_ne!(empty_digest, first, "fixture table must change the digest");
    let replaced = empty.with_workspace_packages(packages.clone());
    assert_eq!(
        replaced.cache_digest(),
        first,
        "replacing the package table must reset the memoized digest"
    );
    assert_eq!(
        computations(),
        start + 3,
        "the empty map and the replaced map each render once"
    );
    let _ = fs::remove_dir_all(&root);
}

// ── load_alias_map ────────────────────────────────────────────────────

#[test]
fn nested_fingerprint_follows_extends_base_and_unreadable_configs() -> Result<(), String> {
    let root = temp_dir("nested-fingerprint");
    let files = vec![PathBuf::from("packages/a/src/x.ts")];
    assert_eq!(nested_configs_fingerprint(&root, &files), None);
    write(
        &root,
        "packages/a/tsconfig.json",
        r#"{"extends":"./tsconfig.base.json"}"#,
    );
    write(
        &root,
        "packages/a/tsconfig.base.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    let first = nested_configs_fingerprint(&root, &files).ok_or("base paths own")?;
    write(
        &root,
        "packages/a/tsconfig.base.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["lib/*"]}}}"#,
    );
    let second = nested_configs_fingerprint(&root, &files).ok_or("base paths own")?;
    assert_ne!(
        first, second,
        "an extends-base edit must move the fingerprint"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn returns_none_when_no_config_file_present() {
    let root = temp_dir("no-config");
    assert!(load_alias_map(&root).is_none());
}

#[test]
fn config_missing_advice_discloses_discovery_scope() {
    // #8715/#12754: a monorepo with only package-level tsconfigs that
    // cannot be used hits ConfigMissing; the advice must name the root
    // discovery scope and point at the importing package's config.
    let (why, recovery) = TsAliasMapLoadGap::ConfigMissing.parts();
    assert!(
        why.contains("only those two workspace-root configs"),
        "why must name the discovery scope: {why}"
    );
    assert!(
        recovery.contains("importing package's tsconfig.json"),
        "recovery must name the scope boundary: {recovery}"
    );
    let (why, recovery) = TsAliasMapLoadGap::ExtendsUnsupported {
        config: "tsconfig.json",
    }
    .parts();
    assert!(
        recovery
            .contains("extends chains are followed only for relative bases inside the workspace"),
        "extends recovery must name the scope boundary: {recovery}"
    );
    assert!(
        why.contains("workspace root"),
        "extends why must name the workspace-root config: {why}"
    );
}

#[test]
fn missing_base_is_ignored_only_when_the_config_sets_base_url_and_paths() {
    // #11204: a base that cannot be read cannot change alias resolution
    // when the extending config declares both keys itself.
    let root = temp_dir("extends");
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./base","compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    assert!(load_alias_map(&root).is_some());
    let root = temp_dir("extends-package-name");
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"@tsconfig/node20/tsconfig.json","compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    assert!(load_alias_map(&root).is_some());
    // Without its own baseUrl the inherited value is unknown: fail closed.
    let root = temp_dir("extends-missing-base-url");
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./base","compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
    );
    assert!(load_alias_map(&root).is_none());
}

#[test]
fn extends_chain_resolves_paths_from_base_config() -> Result<(), String> {
    let root = temp_dir("extends-chain");
    write(
        &root,
        "tsconfig.base.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json"}"#,
    );
    write(&root, "src/owner.ts", "export function owner() {}");
    let map = load_alias_map(&root).ok_or("extends chain should load")?;
    let resolved = map.resolve("@/owner").ok_or("alias should resolve")?;
    assert_eq!(
        resolved.to_string_lossy().replace('\\', "/"),
        "src/owner.ts"
    );
    Ok(())
}

#[test]
fn extends_child_paths_override_base_paths() -> Result<(), String> {
    let root = temp_dir("extends-override");
    write(
        &root,
        "tsconfig.base.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/owner":["src/base-owner"]}}}"#,
    );
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json","compilerOptions":{"paths":{"@/owner":["src/child-owner"]}}}"#,
    );
    write(&root, "src/base-owner.ts", "export const v = 1;");
    write(&root, "src/child-owner.ts", "export const v = 2;");
    let map = load_alias_map(&root).ok_or("extends chain should load")?;
    let resolved = map.resolve("@/owner").ok_or("alias should resolve")?;
    assert_eq!(
        resolved.to_string_lossy().replace('\\', "/"),
        "src/child-owner.ts"
    );
    Ok(())
}

#[test]
fn extends_child_empty_paths_replaces_base_paths() -> Result<(), String> {
    // `tsc` replaces the inherited `paths` object whole when the
    // extending config declares `paths`, even when it declares it
    // empty: base aliases the child does not redeclare are gone.
    let root = temp_dir("extends-empty-paths");
    write(
        &root,
        "tsconfig.base.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/owner":["src/base-owner"]}}}"#,
    );
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json","compilerOptions":{"paths":{}}}"#,
    );
    write(&root, "src/base-owner.ts", "export const v = 1;");
    let map = load_alias_map(&root).ok_or("extends chain should load")?;
    assert!(map.resolve("@/owner").is_none());
    Ok(())
}

#[test]
fn extends_child_paths_replace_base_paths_partially() -> Result<(), String> {
    // A child that redeclares one of two base aliases keeps its own and
    // drops the other: whole-object replacement, not a per-key merge.
    let root = temp_dir("extends-partial-paths");
    write(
        &root,
        "tsconfig.base.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/owner":["src/base-owner"],"@/other":["src/other"]}}}"#,
    );
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json","compilerOptions":{"paths":{"@/owner":["src/child-owner"]}}}"#,
    );
    write(&root, "src/base-owner.ts", "export const v = 1;");
    write(&root, "src/child-owner.ts", "export const v = 2;");
    write(&root, "src/other.ts", "export const v = 3;");
    let map = load_alias_map(&root).ok_or("extends chain should load")?;
    let resolved = map.resolve("@/owner").ok_or("own alias should resolve")?;
    assert_eq!(
        resolved.to_string_lossy().replace('\\', "/"),
        "src/child-owner.ts"
    );
    assert!(
        map.resolve("@/other").is_none(),
        "base alias the child does not redeclare must be gone"
    );
    Ok(())
}

#[test]
fn extends_chain_at_max_hops_loads_but_one_more_fails_closed() -> Result<(), String> {
    // Pins MAX_EXTENDS_DEPTH exactly: root plus 8 bases (deepest at
    // depth 8) loads; root plus 9 bases (deepest at depth 9) fails
    // closed with no map.
    for (label, depth) in [("extends-max-loads", 8), ("extends-max-plus-one", 9)] {
        let root = temp_dir(label);
        for i in (0..depth).rev() {
            let body = if i + 1 == depth {
                r#"{"compilerOptions":{"baseUrl":".","paths":{}}}"#.to_string()
            } else {
                format!("{{\"extends\":\"./c{}.json\"}}", i + 1)
            };
            write(&root, &format!("c{i}.json"), &body);
        }
        write(&root, "tsconfig.json", r#"{"extends":"./c0.json"}"#);
        if depth == 8 {
            assert!(
                load_alias_map(&root).is_some(),
                "an 8-deep chain is within the bound and must load"
            );
        } else {
            assert!(
                load_alias_map(&root).is_none(),
                "a 9-deep chain exceeds the bound and must fail closed"
            );
        }
    }
    Ok(())
}

#[test]
fn extends_cycle_fails_closed() {
    let root = temp_dir("extends-cycle");
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json"}"#,
    );
    write(
        &root,
        "tsconfig.base.json",
        r#"{"extends":"./tsconfig.json","compilerOptions":{"baseUrl":".","paths":{}}}"#,
    );
    assert!(load_alias_map(&root).is_none());
}

#[test]
fn inherited_base_url_is_anchored_at_the_declaring_config() -> Result<(), String> {
    // #11204: `baseUrl` resolves against the config that declares it, so a
    // base in `config/` maps `@/*` under `config/src`, never `src`.
    let root = temp_dir("extends-subdir");
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./config/tsconfig.base.json"}"#,
    );
    write(
        &root,
        "config/tsconfig.base.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    write(&root, "config/src/x.ts", "export const x = 1;");
    write(&root, "src/x.ts", "export const x = 2;");
    let map = load_alias_map(&root).ok_or("subdirectory base must load")?;
    assert_eq!(map.resolve("@/x"), Some(PathBuf::from("config/src/x.ts")));
    // A child that sets its own baseUrl rebases the inherited paths there.
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./config/tsconfig.base.json","compilerOptions":{"baseUrl":"."}}"#,
    );
    let map = load_alias_map(&root).ok_or("child baseUrl must load")?;
    assert_eq!(map.resolve("@/x"), Some(PathBuf::from("src/x.ts")));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn extends_target_outside_the_root_or_symlinked_fails_closed() {
    let outer = temp_dir("extends-outside");
    let root = outer.join("repo");
    write(
        &outer,
        "tsconfig.base.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"../tsconfig.base.json"}"#,
    );
    assert!(load_alias_map(&root).is_none());
    // A base whose baseUrl climbs above the root keeps the named
    // absolute/escaping limitation instead of resolving outside.
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":"..","paths":{"@/*":["src/*"]}}}"#,
    );
    assert!(load_alias_map(&root).is_some_and(|map| map.base_url_absolute()));
    #[cfg(unix)]
    {
        let linked = temp_dir("extends-symlink");
        write(
            &linked,
            "real/tsconfig.base.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
        );
        assert!(
            std::os::unix::fs::symlink(
                linked.join("real/tsconfig.base.json"),
                linked.join("base.json"),
            )
            .is_ok(),
            "fixture symlink must be created"
        );
        write(&linked, "tsconfig.json", r#"{"extends":"./base.json"}"#);
        assert!(load_alias_map(&linked).is_none());
        // Control: the same base reached through its real path loads.
        write(
            &linked,
            "tsconfig.json",
            r#"{"extends":"./real/tsconfig.base.json"}"#,
        );
        assert!(load_alias_map(&linked).is_some());
        // A symlinked DIRECTORY in the middle of the path is refused too.
        assert!(
            std::os::unix::fs::symlink(linked.join("real"), linked.join("shared")).is_ok(),
            "fixture directory symlink must be created"
        );
        write(
            &linked,
            "tsconfig.json",
            r#"{"extends":"./shared/tsconfig.base.json"}"#,
        );
        assert!(load_alias_map(&linked).is_none());
        // An extensionless target whose preferred `<target>.json` is a
        // symlink must not fall back to the bare `<target>` file.
        write(
            &linked,
            "fallback",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["wrong/*"]}}}"#,
        );
        assert!(
            std::os::unix::fs::symlink(
                linked.join("real/tsconfig.base.json"),
                linked.join("fallback.json"),
            )
            .is_ok(),
            "fixture symlink must be created"
        );
        write(&linked, "tsconfig.json", r#"{"extends":"./fallback"}"#);
        assert!(load_alias_map(&linked).is_none());
        let _ = std::fs::remove_dir_all(&linked);
    }
    let _ = std::fs::remove_dir_all(&outer);
}

#[test]
fn explicit_null_clears_an_inherited_option() {
    let root = temp_dir("extends-null");
    write(
        &root,
        "tsconfig.base.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    write(&root, "src/x.ts", "export const x = 1;\n");
    // Control: the inherited map resolves.
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json"}"#,
    );
    let map = load_alias_map(&root);
    assert_eq!(
        map.as_ref().and_then(|map| map.resolve("@/x")),
        Some(PathBuf::from("src/x.ts"))
    );
    // `paths: null` clears the inherited paths: nothing resolves.
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json","compilerOptions":{"baseUrl":".","paths":null}}"#,
    );
    let map = load_alias_map(&root);
    assert!(
        map.as_ref().and_then(|map| map.resolve("@/x")).is_none(),
        "a null paths must not keep the inherited aliases"
    );
    // `baseUrl: null` clears the inherited anchor. The inherited `src/*`
    // is then a non-relative template with no `baseUrl`, which `tsc`
    // rejects (#12760): the key is kept and nothing resolves through it.
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json","compilerOptions":{"baseUrl":null}}"#,
    );
    let map = load_alias_map(&root);
    assert!(map.as_ref().is_some_and(|map| map.paths_key_matches("@/x")));
    assert!(map.as_ref().and_then(|map| map.resolve("@/x")).is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cycle_below_a_self_sufficient_config_still_fails_closed() {
    let root = temp_dir("extends-nested-cycle");
    write(&root, "b.json", r#"{"extends":"./tsconfig.json"}"#);
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./b.json","compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    assert!(load_alias_map(&root).is_none());
    // Control: a missing (not cyclic) base is ignored for the same config.
    write(&root, "b.json", r#"{"extends":"./missing.json"}"#);
    assert!(load_alias_map(&root).is_some());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn extensionless_target_and_relative_root_follow_the_chain() {
    let root = temp_dir("extends-extensionless");
    write(
        &root,
        "config/tsconfig.base.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    write(&root, "config/src/x.ts", "export const x = 1;\n");
    write(
        &root,
        "packages/a/tsconfig.json",
        r#"{"extends":"../../config/tsconfig.base"}"#,
    );
    let target = extends_target_path(
        &root,
        &root.join("packages/a"),
        "../../config/tsconfig.base",
    );
    assert_eq!(target, Some(root.join("config/tsconfig.base.json")));
    // A relative root (`.`-style) normalizes to the empty path; a chain
    // climbing back to it stays inside, one more `..` escapes.
    assert_eq!(
        normalize_lexically(Path::new("./packages/a/../..")),
        Some(PathBuf::new())
    );
    assert_eq!(normalize_lexically(Path::new("./packages/../..")), None);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn malformed_tsconfig_returns_none_and_blocks_jsconfig_fallback() {
    // A malformed tsconfig.json fails closed: `load_alias_map` returns
    // None and must NOT fall through to a well-formed jsconfig.json —
    // silently honoring a different config than the one the project
    // declares would manufacture alias evidence.
    let root = temp_dir("malformed-tsconfig");
    write(&root, "tsconfig.json", "{ not valid json");
    write(
        &root,
        "jsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    assert!(
        load_alias_map(&root).is_none(),
        "malformed tsconfig.json must fail closed and block the jsconfig.json fallback"
    );
}

#[test]
fn returns_none_when_references_present() {
    let root = temp_dir("refs");
    write(
        &root,
        "tsconfig.json",
        r#"{"references":[{"path":"./pkg"}],"compilerOptions":{"baseUrl":".","paths":{}}}"#,
    );
    assert!(load_alias_map(&root).is_none());
}

/// The Vite template layout: a solution-style root that references
/// `tsconfig.app.json` and `tsconfig.node.json` beside it.
fn solution_root(label: &str, app: &str) -> PathBuf {
    let root = temp_dir(label);
    write(
        &root,
        "tsconfig.json",
        r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"./tsconfig.node.json"}]}"#,
    );
    write(&root, "tsconfig.app.json", app);
    write(
        &root,
        "tsconfig.node.json",
        r#"{"compilerOptions":{"strict":true},"include":["vite.config.ts"]}"#,
    );
    write(&root, "src/owner.ts", "export const owner = 1;\n");
    root
}

#[test]
fn solution_style_root_resolves_through_its_referenced_sibling() -> Result<(), String> {
    for (label, app) in [
        (
            "references-no-base-url",
            r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}},"include":["src"]}"#,
        ),
        (
            "references-base-url",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
        ),
    ] {
        let root = solution_root(label, app);
        let map = load_alias_map(&root).ok_or("the solution config must load")?;
        assert_eq!(
            resolved(&map, "@/owner").as_deref(),
            Some("src/owner.ts"),
            "{label}"
        );
        assert_eq!(resolved(&map, "@/missing"), None, "{label}");
        assert!(map.paths_key_matches("@/owner") && !map.is_empty());
        for config in ["tsconfig.json", "tsconfig.app.json", "tsconfig.node.json"] {
            assert!(map.models_config(&root.join(config)), "{label}: {config}");
        }
        assert!(!map.models_config(&root.join("tsconfig.spec.json")));
        assert!(config_file_owns_paths(&root, &root.join("tsconfig.json")));
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(())
}

#[test]
fn solution_style_root_own_paths_are_not_a_project() -> Result<(), String> {
    // `"files": []` compiles nothing, so the root's own `paths` govern no
    // importer: only the referenced project answers.
    let root = solution_root(
        "references-solution-own-paths",
        r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
    );
    write(&root, "other/owner.ts", "export const decoy = 1;\n");
    write(
        &root,
        "tsconfig.json",
        r#"{"files":[],"compilerOptions":{"paths":{"@/*":["./other/*"],"root-only":["./other/owner.ts"]}},"references":[{"path":"./tsconfig.app.json"}]}"#,
    );
    let map = load_alias_map(&root).ok_or("the solution config must load")?;
    assert_eq!(resolved(&map, "@/owner").as_deref(), Some("src/owner.ts"));
    assert_eq!(resolved(&map, "root-only"), None);
    assert!(!map.paths_key_matches("root-only"));

    // Without `"files": []` the root compiles files too, so it is a
    // project whose different answer must be respected.
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./other/*"]}},"references":[{"path":"./tsconfig.app.json"}]}"#,
    );
    let map = load_alias_map(&root).ok_or("the referencing config must load")?;
    assert_eq!(resolved(&map, "@/owner"), None);
    assert!(map.paths_key_matches("@/owner"));
    // An `extends` could inherit `include`, so `"files": []` alone does
    // not make the config solution-style.
    write(&root, "base.json", r#"{"include":["other"]}"#);
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./base.json","files":[],"compilerOptions":{"paths":{"@/*":["./other/*"]}},"references":[{"path":"./tsconfig.app.json"}]}"#,
    );
    let map = load_alias_map(&root).ok_or("the extending config must load")?;
    assert_eq!(resolved(&map, "@/owner"), None);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn referenced_siblings_must_agree_on_a_specifier() -> Result<(), String> {
    let root = solution_root(
        "references-disagree",
        r#"{"compilerOptions":{"paths":{"@/*":["./src/*"],"app-only/*":["./src/*"]}}}"#,
    );
    write(&root, "spec/owner.ts", "export const decoy = 1;\n");
    write(
        &root,
        "tsconfig.json",
        r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"./tsconfig.spec.json"}]}"#,
    );
    // Same key, different file: which one applies depends on project
    // membership, which is not modeled.
    write(
        &root,
        "tsconfig.spec.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./spec/*"]}}}"#,
    );
    let map = load_alias_map(&root).ok_or("the solution config must load")?;
    assert_eq!(resolved(&map, "@/owner"), None);
    assert_eq!(
        map.unresolve_cause_for("@/owner"),
        TsAliasUnresolveCause::CandidateUnresolved
    );
    // A key only one project declares is still answered by that project.
    assert_eq!(
        resolved(&map, "app-only/owner").as_deref(),
        Some("src/owner.ts")
    );
    // One claiming project that cannot resolve leaves it unresolved.
    write(
        &root,
        "tsconfig.spec.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./nowhere/*"]}}}"#,
    );
    let map = load_alias_map(&root).ok_or("the solution config must load")?;
    assert_eq!(resolved(&map, "@/owner"), None);
    // Agreement, here through a shared base both siblings extend.
    write(
        &root,
        "tsconfig.base.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
    );
    for sibling in ["tsconfig.app.json", "tsconfig.spec.json"] {
        write(&root, sibling, r#"{"extends":"./tsconfig.base.json"}"#);
    }
    let map = load_alias_map(&root).ok_or("the solution config must load")?;
    assert_eq!(resolved(&map, "@/owner").as_deref(), Some("src/owner.ts"));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn siblings_extending_the_referencing_root_inherit_its_paths() -> Result<(), String> {
    // The Angular layout: the root declares `paths` and references
    // projects that extend it. A base's `references` are not inherited.
    let root = temp_dir("references-angular");
    write(
        &root,
        "tsconfig.json",
        r#"{"files":[],"compilerOptions":{"baseUrl":"./","paths":{"@app/*":["src/app/*"]}},"references":[{"path":"./tsconfig.app.json"},{"path":"./tsconfig.spec.json"}]}"#,
    );
    for sibling in ["tsconfig.app.json", "tsconfig.spec.json"] {
        write(&root, sibling, r#"{"extends":"./tsconfig.json"}"#);
    }
    write(&root, "src/app/owner.ts", "export const owner = 1;\n");
    let map = load_alias_map(&root).ok_or("the Angular layout must load")?;
    assert_eq!(
        resolved(&map, "@app/owner").as_deref(),
        Some("src/app/owner.ts")
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn an_unclaiming_project_with_a_base_url_can_still_answer() -> Result<(), String> {
    // The tools project has no key for `lib/*`, but its `baseUrl` makes
    // `tsc` look for `tools/lib/owner` first. Membership is not modeled,
    // so the app's alias is credited only when nothing sits there.
    let app = r#"{"compilerOptions":{"paths":{"lib/*":["./src/*"]}}}"#;
    let root = solution_root("references-base-url-competes", app);
    write(
        &root,
        "tsconfig.node.json",
        r#"{"compilerOptions":{"baseUrl":"./tools"},"include":["tools"]}"#,
    );
    let map = load_alias_map(&root).ok_or("the solution-style root must load")?;
    assert_eq!(resolved(&map, "lib/owner").as_deref(), Some("src/owner.ts"));
    write(&root, "tools/lib/owner.ts", "export const owner = 2;\n");
    assert_eq!(resolved(&map, "lib/owner"), None);
    assert!(map.paths_key_matches("lib/owner"));
    // A declaration file there is just as much an answer.
    let _ = fs::remove_file(root.join("tools/lib/owner.ts"));
    assert_eq!(resolved(&map, "lib/owner").as_deref(), Some("src/owner.ts"));
    write(&root, "tools/lib/owner.d.ts", "export {};\n");
    assert_eq!(resolved(&map, "lib/owner"), None);
    assert!(map.base_url_in_effect());
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn unreadable_or_nested_references_fail_closed() {
    let app = r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#;
    for (label, root_config, extra) in [
        (
            "missing-target",
            r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"./tsconfig.gone.json"}]}"#,
            None,
        ),
        (
            "outside-root",
            r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"../outside/tsconfig.json"}]}"#,
            None,
        ),
        (
            "not-an-array",
            r#"{"files":[],"references":{"path":"./tsconfig.app.json"}}"#,
            None,
        ),
        (
            "entry-without-path",
            r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{}]}"#,
            None,
        ),
        (
            "self-reference",
            r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"./tsconfig.json"}]}"#,
            None,
        ),
        (
            "sibling-with-references",
            r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"./tsconfig.lib.json"}]}"#,
            Some((
                "tsconfig.lib.json",
                r#"{"references":[{"path":"./tsconfig.app.json"}]}"#,
            )),
        ),
        (
            "sibling-unparseable",
            r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"./tsconfig.lib.json"}]}"#,
            Some(("tsconfig.lib.json", "{ not json")),
        ),
        (
            "sibling-package-extends",
            r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"./tsconfig.lib.json"}]}"#,
            Some(("tsconfig.lib.json", r#"{"extends":"@scope/tsconfig"}"#)),
        ),
    ] {
        let root = solution_root(&format!("references-closed-{label}"), app);
        // Control: the same root loads before the reference is broken,
        // so a refusal below is about the reference and not the setup.
        assert!(load_alias_map(&root).is_some(), "{label}: control");
        write(&root, "tsconfig.json", root_config);
        assert_eq!(
            fs::read_to_string(root.join("tsconfig.json"))
                .ok()
                .as_deref(),
            Some(root_config),
            "{label}: fixture"
        );
        if let Some((name, body)) = extra {
            write(&root, name, body);
            assert_eq!(
                fs::read_to_string(root.join(name)).ok().as_deref(),
                Some(body),
                "{label}: fixture"
            );
        }
        assert!(load_alias_map(&root).is_none(), "{label}");
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn references_to_other_directories_leave_the_config_its_own_paths() -> Result<(), String> {
    let root = temp_dir("references-other-dirs");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}},"references":[{"path":"./packages/lib"},{"path":"packages/tool/tsconfig.build.json"}]}"#,
    );
    write(
        &root,
        "packages/lib/tsconfig.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./lib-src/*"]}}}"#,
    );
    write(&root, "packages/tool/tsconfig.build.json", "{}");
    write(&root, "src/owner.ts", "export const owner = 1;\n");
    let map = load_alias_map(&root).ok_or("in-root references must not refuse the config")?;
    assert_eq!(resolved(&map, "@/owner").as_deref(), Some("src/owner.ts"));
    assert!(!map.models_config(&root.join("packages/lib/tsconfig.json")));
    // A solution-style root with no same-directory project declares
    // nothing an importer here could use.
    write(
        &root,
        "tsconfig.json",
        r#"{"files":[],"references":[{"path":"./packages/lib"}]}"#,
    );
    assert!(load_alias_map(&root).is_none());
    // `references` on an `extends` base are never inherited.
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json"}"#,
    );
    write(
        &root,
        "tsconfig.base.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}},"references":[{"path":"./tsconfig.gone.json"}]}"#,
    );
    let map = load_alias_map(&root).ok_or("a base's references must be ignored")?;
    assert_eq!(resolved(&map, "@/owner").as_deref(), Some("src/owner.ts"));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn nested_fingerprint_and_digest_follow_a_referenced_sibling() -> Result<(), String> {
    let root = temp_dir("references-fingerprint");
    let files = vec![PathBuf::from("packages/a/src/owner.ts")];
    write(
        &root,
        "packages/a/tsconfig.json",
        r#"{"files":[],"references":[{"path":"./tsconfig.app.json"}]}"#,
    );
    write(
        &root,
        "packages/a/tsconfig.app.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
    );
    write(
        &root,
        "packages/a/src/owner.ts",
        "export const owner = 1;\n",
    );
    write(
        &root,
        "packages/a/lib/owner.ts",
        "export const other = 1;\n",
    );
    let empty = TsAliasMap::workspace_packages_only(&root, Default::default());
    let nested = empty
        .nested_for(&root.join("packages/a"))
        .map_err(|()| "the package solution config must compile")?;
    assert_eq!(
        resolved(&nested, "@/owner").as_deref(),
        Some("packages/a/src/owner.ts")
    );
    let first = nested_configs_fingerprint(&root, &files).ok_or("the sibling owns paths")?;
    write(
        &root,
        "packages/a/tsconfig.app.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./lib/*"]}}}"#,
    );
    let second = nested_configs_fingerprint(&root, &files).ok_or("the sibling owns paths")?;
    assert_ne!(first, second, "a sibling edit must move the fingerprint");
    let edited = empty
        .nested_for(&root.join("packages/a"))
        .map_err(|()| "the edited package config must compile")?;
    assert_eq!(
        resolved(&edited, "@/owner").as_deref(),
        Some("packages/a/lib/owner.ts")
    );
    assert_ne!(nested.cache_digest(), edited.cache_digest());
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn returns_none_when_neither_base_url_nor_paths_is_set() {
    let root = temp_dir("no-base-url-no-paths");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"strict":true}}"#,
    );
    assert!(load_alias_map(&root).is_none());
    // `"paths": null` clears, so nothing is declared either.
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":null}}"#,
    );
    assert!(load_alias_map(&root).is_none());
}

fn resolved(map: &TsAliasMap, specifier: &str) -> Option<String> {
    map.resolve(specifier)
        .map(|path| path.to_string_lossy().replace('\\', "/"))
}

#[test]
fn relative_paths_resolve_without_base_url() -> Result<(), String> {
    // #12760: the create-next-app default. `tsc` anchors the template at
    // the directory of the config that declares `paths`.
    for config in ["tsconfig.json", "jsconfig.json"] {
        let root = temp_dir(&format!("no-base-url-{config}"));
        write(
            &root,
            config,
            r#"{"compilerOptions":{"paths":{"@/*":["./src/*"],"@owner":["./src/owner.ts"],"@win/*":[".\\src\\*"]}}}"#,
        );
        write(&root, "src/owner.ts", "export const owner = 1;\n");
        // A same-named file at a different anchor must not be chosen.
        write(&root, "owner.ts", "export const decoy = 1;\n");
        let map = load_alias_map(&root).ok_or("a no-baseUrl config must load")?;
        assert_eq!(
            resolved(&map, "@/owner").as_deref(),
            Some("src/owner.ts"),
            "{config}"
        );
        assert_eq!(
            resolved(&map, "@owner").as_deref(),
            Some("src/owner.ts"),
            "{config}"
        );
        // `tsc` reads a backslash-separated target as the same path.
        assert_eq!(
            resolved(&map, "@win/owner").as_deref(),
            Some("src/owner.ts"),
            "{config}"
        );
        assert_eq!(resolved(&map, "@/missing"), None, "{config}");
        assert!(map.models_config(&root.join(config)));
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(())
}

#[test]
fn non_relative_template_without_base_url_blocks_its_key() -> Result<(), String> {
    // `tsc` rejects `src/*` here (TS5090). The key still wins selection,
    // so neither the broader alias nor a workspace package may take it.
    let root = temp_dir("no-base-url-non-relative");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"@/lib/*":["src/*"],"@/*":["./fallback/*"],"plain":["src/owner.ts"]}}}"#,
    );
    write(&root, "src/owner.ts", "export const owner = 1;\n");
    write(&root, "fallback/lib/owner.ts", "export const decoy = 1;\n");
    write(&root, "fallback/other.ts", "export const other = 1;\n");
    let map = load_alias_map(&root).ok_or("the config must still load")?;
    assert_eq!(resolved(&map, "@/lib/owner"), None);
    assert_eq!(resolved(&map, "plain"), None);
    assert!(map.paths_key_matches("@/lib/owner"));
    assert_eq!(
        map.unresolve_cause_for("@/lib/owner"),
        TsAliasUnresolveCause::CandidateUnresolved
    );
    // The relative sibling key is unaffected.
    assert_eq!(
        resolved(&map, "@/other").as_deref(),
        Some("fallback/other.ts")
    );
    // The same template is valid once a `baseUrl` anchors it.
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/lib/*":["src/*"]}}}"#,
    );
    let map = load_alias_map(&root).ok_or("the baseUrl config must load")?;
    assert_eq!(
        resolved(&map, "@/lib/owner").as_deref(),
        Some("src/owner.ts")
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn inherited_paths_without_base_url_anchor_at_the_declaring_config() -> Result<(), String> {
    // Same-directory base, then a base in `config/`: the template is
    // relative to the file that declares `paths`, not the extending one.
    let root = temp_dir("no-base-url-inherited");
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json"}"#,
    );
    write(
        &root,
        "tsconfig.base.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
    );
    write(&root, "src/owner.ts", "export const owner = 1;\n");
    write(&root, "config/src/owner.ts", "export const decoy = 1;\n");
    let map = load_alias_map(&root).ok_or("same-directory inherited paths must load")?;
    assert_eq!(resolved(&map, "@/owner").as_deref(), Some("src/owner.ts"));
    assert!(map.models_config(&root.join("tsconfig.json")));
    assert!(map.models_config(&root.join("tsconfig.base.json")));

    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./config/tsconfig.base.json"}"#,
    );
    write(
        &root,
        "config/tsconfig.base.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
    );
    let map = load_alias_map(&root).ok_or("cross-directory inherited paths must load")?;
    assert_eq!(
        resolved(&map, "@/owner").as_deref(),
        Some("config/src/owner.ts")
    );
    // The same-directory base is no longer part of the chain.
    assert!(!map.models_config(&root.join("tsconfig.base.json")));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn base_url_from_either_side_of_the_chain_still_anchors_paths() -> Result<(), String> {
    let root = temp_dir("no-base-url-mixed-chain");
    write(&root, "src/owner.ts", "export const owner = 1;\n");
    write(&root, "config/src/owner.ts", "export const decoy = 1;\n");
    // Inherited `baseUrl` (declared in `config/`), own non-relative paths.
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./config/base.json","compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
    );
    write(
        &root,
        "config/base.json",
        r#"{"compilerOptions":{"baseUrl":"."}}"#,
    );
    let map = load_alias_map(&root).ok_or("inherited baseUrl must load")?;
    assert_eq!(
        resolved(&map, "@/owner").as_deref(),
        Some("config/src/owner.ts")
    );
    // Own `baseUrl`, inherited paths: the extending config's anchor wins.
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./config/base.json","compilerOptions":{"baseUrl":"."}}"#,
    );
    write(
        &root,
        "config/base.json",
        r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
    );
    let map = load_alias_map(&root).ok_or("own baseUrl must load")?;
    assert_eq!(resolved(&map, "@/owner").as_deref(), Some("src/owner.ts"));
    // An explicit `null` clears the inherited `baseUrl`; the inherited
    // non-relative template then has no anchor `tsc` accepts.
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./config/base.json","compilerOptions":{"baseUrl":null}}"#,
    );
    write(
        &root,
        "config/base.json",
        r#"{"compilerOptions":{"baseUrl":"..","paths":{"@/*":["src/*"]}}}"#,
    );
    let map = load_alias_map(&root).ok_or("cleared baseUrl must still load")?;
    assert_eq!(resolved(&map, "@/owner"), None);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn unfollowable_base_is_not_ignored_for_paths_without_base_url() {
    // The package base could supply the `baseUrl` that anchors these
    // templates, so own `paths` alone is not self-sufficient.
    let root = temp_dir("no-base-url-package-base");
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"@scope/tsconfig","compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
    );
    write(&root, "src/owner.ts", "export const owner = 1;\n");
    assert!(load_alias_map(&root).is_none());
}

#[test]
fn a_map_models_only_the_configs_it_was_compiled_from() -> Result<(), String> {
    let root = temp_dir("modeled-configs");
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json","compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
    );
    write(
        &root,
        "tsconfig.base.json",
        r#"{"extends":"./tsconfig.options.json","compilerOptions":{"paths":{"old/*":["./old/*"]}}}"#,
    );
    write(
        &root,
        "tsconfig.options.json",
        r#"{"compilerOptions":{"strict":true}}"#,
    );
    for sibling in ["tsconfig.spec.json", "jsconfig.json"] {
        write(
            &root,
            sibling,
            r#"{"compilerOptions":{"paths":{"spec/*":["./spec/*"]}}}"#,
        );
    }
    let map = load_alias_map(&root).ok_or("the chain must load")?;
    assert!(map.models_config(&root.join("tsconfig.json")));
    assert!(map.models_config(&root.join("./tsconfig.options.json")));
    assert!(
        !map.models_config(&root.join("tsconfig.base.json")),
        "a base whose paths were replaced is not stated by the map"
    );
    assert!(!map.models_config(&root.join("tsconfig.spec.json")));
    assert!(!map.models_config(&root.join("jsconfig.json")));
    let packages_only = TsAliasMap::workspace_packages_only(&root, Default::default());
    assert!(!packages_only.models_config(&root.join("tsconfig.json")));
    // A config between the selected one and the replaced base inherits
    // the replaced `paths` without declaring any: not modeled either.
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.mid.json","compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
    );
    write(
        &root,
        "tsconfig.mid.json",
        r#"{"extends":"./tsconfig.base.json","include":["test"]}"#,
    );
    let map = load_alias_map(&root).ok_or("the longer chain must load")?;
    assert!(map.models_config(&root.join("tsconfig.json")));
    assert!(map.models_config(&root.join("tsconfig.options.json")));
    assert!(!map.models_config(&root.join("tsconfig.mid.json")));
    assert!(!map.models_config(&root.join("tsconfig.base.json")));
    // Once the selected config inherits those `paths` instead, the
    // whole chain states the same aliases.
    write(
        &root,
        "tsconfig.json",
        r#"{"extends":"./tsconfig.mid.json"}"#,
    );
    let map = load_alias_map(&root).ok_or("the inheriting chain must load")?;
    assert!(map.models_config(&root.join("tsconfig.mid.json")));
    assert!(map.models_config(&root.join("tsconfig.base.json")));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn single_star_glob_resolves_to_unique_file() -> Result<(), String> {
    let root = temp_dir("single-star");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    write(&root, "src/owner.ts", "export function owner() {}");

    let map = load_alias_map(&root).ok_or("should parse")?;
    let resolved = map.resolve("@/owner").ok_or("should resolve")?;
    // Normalize separators for assertion
    let resolved_str = resolved.to_string_lossy().replace('\\', "/");
    assert_eq!(resolved_str, "src/owner.ts");
    Ok(())
}

/// A root config whose only alias is `@/*` with `value` as its target
/// list, anchored by `baseUrl: "."`.
fn fallback_map(root: &Path, value: &str) -> Result<TsAliasMap, String> {
    write(
        root,
        "tsconfig.json",
        &format!(r#"{{"compilerOptions":{{"baseUrl":".","paths":{{"@/*":{value}}}}}}}"#),
    );
    load_alias_map(root).ok_or_else(|| "the fallback config must load".to_string())
}

/// The monorepo idiom `"@acme/*": ["packages/*/src"]` names a directory;
/// the compiler loads its `index` file. Pinned for a pattern key and an
/// exact key, with a sibling package as the wrong answer.
#[test]
fn directory_target_resolves_to_its_index_file() -> Result<(), String> {
    let root = temp_dir("directory-index");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{
                "@acme/*":["packages/*/src"],
                "core":["packages/core/src"]
            }}}"#,
    );
    write(&root, "packages/core/src/index.ts", "export {}");
    write(&root, "packages/ui/src/index.tsx", "export {}");
    write(&root, "packages/empty/src/other.ts", "export {}");

    let map = load_alias_map(&root).ok_or("should parse")?;
    let resolved = |specifier: &str| {
        map.resolve(specifier)
            .map(|path| path.to_string_lossy().replace('\\', "/"))
    };
    assert_eq!(
        resolved("@acme/core").as_deref(),
        Some("packages/core/src/index.ts")
    );
    assert_eq!(
        resolved("@acme/ui").as_deref(),
        Some("packages/ui/src/index.tsx")
    );
    assert_eq!(
        resolved("core").as_deref(),
        Some("packages/core/src/index.ts")
    );
    // A directory with no index file resolves nothing.
    assert_eq!(resolved("@acme/empty"), None);
    Ok(())
}

/// Fail-closed neighbors of the directory `index` probe: a file beside
/// the directory, two index files, and a directory whose `package.json`
/// would pick the entry instead.
#[test]
fn directory_target_with_a_competing_answer_fails_closed() -> Result<(), String> {
    let root = temp_dir("directory-index-closed");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@acme/*":["packages/*"]}}}"#,
    );
    write(&root, "packages/both.ts", "export {}");
    write(&root, "packages/both/index.ts", "export {}");
    write(&root, "packages/twice/index.ts", "export {}");
    write(&root, "packages/twice/index.js", "export {}");
    write(
        &root,
        "packages/manifest/package.json",
        r#"{"main":"lib.ts"}"#,
    );
    write(&root, "packages/manifest/index.ts", "export {}");
    write(&root, "packages/plain/index.ts", "export {}");

    let map = load_alias_map(&root).ok_or("should parse")?;
    assert_eq!(map.resolve("@acme/both"), None);
    assert_eq!(map.resolve("@acme/twice"), None);
    assert_eq!(map.resolve("@acme/manifest"), None);
    // The control: the same key resolves a plain directory.
    assert_eq!(
        map.resolve("@acme/plain"),
        Some(PathBuf::from("packages/plain/index.ts"))
    );
    Ok(())
}

/// The directory `index` probe follows the effective module resolution,
/// and an unfollowed `extends` base that could set it fails closed.
#[test]
fn directory_target_follows_the_module_resolution() -> Result<(), String> {
    let resolves = |name: &str, config: &str| -> Result<bool, String> {
        let root = temp_dir(name);
        write(&root, "tsconfig.json", config);
        write(
            &root,
            "tsconfig.base.json",
            r#"{"compilerOptions":{"moduleResolution":"nodenext"}}"#,
        );
        write(&root, "packages/core/index.ts", "export {}");
        let map = load_alias_map(&root).ok_or("should parse")?;
        Ok(map.resolve("@acme/core").is_some())
    };
    let config = |head: &str| {
        format!(
            r#"{{{head}"compilerOptions":{{"baseUrl":".","paths":{{"@acme/*":["packages/*"]}}}}}}"#
        )
    };
    assert!(resolves("resolution-default", &config(""))?);
    assert!(!resolves(
        "resolution-inherited",
        &config(r#""extends":"./tsconfig.base.json","#)
    )?);
    // A package-name base is not followed; it could set the resolution.
    assert!(!resolves(
        "resolution-unfollowed",
        &config(r#""extends":"@acme/tsconfig","#)
    )?);
    let own = r#"{"extends":"@acme/tsconfig","compilerOptions":{"moduleResolution":"node10","baseUrl":".","paths":{"@acme/*":["packages/*"]}}}"#;
    assert!(resolves("resolution-own", own)?);
    Ok(())
}

/// The spelling is read from directory listings, so these rows hold on
/// a case-insensitive host too, where opening `generated/owner.ts`
/// would succeed against `generated/Owner.ts` (#16385).
#[test]
fn on_disk_spelling_tells_a_case_variant_from_an_absent_path() {
    let root = temp_dir("disk-spelling");
    write(&root, "generated/Owner.ts", "export {}");
    let spelled = |relative: &str| on_disk_spelling(&root, Path::new(relative));
    assert_eq!(spelled("generated/Owner.ts"), DiskSpelling::Exact);
    assert_eq!(spelled("./generated/./Owner.ts"), DiskSpelling::Exact);
    assert_eq!(spelled("generated/owner.ts"), DiskSpelling::CaseVariant);
    assert_eq!(spelled("Generated/Owner.ts"), DiskSpelling::CaseVariant);
    assert_eq!(spelled("Generated"), DiskSpelling::CaseVariant);
    assert_eq!(spelled("generated/other.ts"), DiskSpelling::Absent);
    assert_eq!(spelled("missing/Owner.ts"), DiskSpelling::Absent);
    assert_eq!(spelled("../generated/Owner.ts"), DiskSpelling::Unknown);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn fallback_array_resolves_the_first_existing_target_in_order() -> Result<(), String> {
    let root = temp_dir("fallback-order");
    write(&root, "src/owner.ts", "export function owner() {}");
    // An unrelated neighbour whose name merely starts with the stem.
    write(&root, "generated/ownership.ts", "export {}");
    let map = fallback_map(&root, r#"["generated/*","src/*"]"#)?;
    assert_eq!(resolved(&map, "@/owner").as_deref(), Some("src/owner.ts"));
    // A missing first directory is also provably absent.
    let map = fallback_map(&root, r#"["nowhere/deep/*","src/*"]"#)?;
    assert_eq!(resolved(&map, "@/owner").as_deref(), Some("src/owner.ts"));
    // Once the earlier target exists, `tsc` stops there: the later
    // same-named file is not what the import names.
    write(&root, "generated/owner.ts", "export function owner() {}");
    let map = fallback_map(&root, r#"["generated/*","src/*"]"#)?;
    assert_eq!(
        resolved(&map, "@/owner").as_deref(),
        Some("generated/owner.ts")
    );
    // No target exists: unresolved, and the key still owns the import.
    assert_eq!(resolved(&map, "@/missing"), None);
    assert!(map.paths_key_matches("@/missing"));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn fallback_stops_at_an_earlier_target_it_cannot_rule_out() -> Result<(), String> {
    // Each earlier target is something `tsc` may resolve but this map
    // does not model. Falling through to `src/owner.ts` would credit a
    // file the import does not name.
    for (label, earlier, file) in [
        ("declaration", "generated/*", Some("generated/owner.d.ts")),
        (
            "directory-manifest",
            "generated/*",
            Some("generated/owner/package.json"),
        ),
        (
            "other-extension",
            "generated/*",
            Some("generated/owner.vue"),
        ),
        ("json-module", "generated/*", Some("generated/owner.json")),
        ("other-case", "generated/*", Some("generated/Owner.ts")),
        ("other-case-dir", "generated/*", Some("Generated/owner.ts")),
        ("multi-star", "generated/*/*", None),
        ("parent-escape", "../generated/*", None),
        ("absolute", "/generated/*", None),
    ] {
        let root = temp_dir(&format!("fallback-unknown-{label}"));
        write(&root, "src/owner.ts", "export function owner() {}");
        if let Some(file) = file {
            write(&root, file, "export {}");
        }
        let map = fallback_map(&root, &format!(r#"["{earlier}","src/*"]"#))?;
        assert_eq!(resolved(&map, "@/owner"), None, "{label}");
        let _ = std::fs::remove_dir_all(&root);
    }
    // A dotted specifier's declaration file carries the extra extension
    // in the middle of its name (`allowArbitraryExtensions`).
    let root = temp_dir("fallback-unknown-arbitrary-extension");
    write(&root, "src/style.css.ts", "export {}");
    let map = fallback_map(&root, r#"["generated/*","src/*"]"#)?;
    assert_eq!(
        resolved(&map, "@/style.css").as_deref(),
        Some("src/style.css.ts")
    );
    write(&root, "generated/style.d.css.ts", "export {}");
    assert_eq!(resolved(&map, "@/style.css"), None);
    let _ = std::fs::remove_dir_all(&root);
    // Two routed files at the earlier target are ambiguous, not absent.
    let root = temp_dir("fallback-unknown-ambiguous");
    write(&root, "src/owner.ts", "export function owner() {}");
    write(&root, "generated/owner.ts", "export {}");
    write(&root, "generated/owner.js", "export {}");
    let map = fallback_map(&root, r#"["generated/*","src/*"]"#)?;
    assert_eq!(resolved(&map, "@/owner"), None);
    // An empty list has no target at all.
    let map = fallback_map(&root, "[]")?;
    assert_eq!(resolved(&map, "@/owner"), None);
    assert!(map.paths_key_matches("@/owner"));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// A target written with an extension loads only what the compiler
/// substitutes for that extension. `generated/owner.ts` is not what
/// `generated/*.mjs` names, so the compiler moves on to `src/*`.
#[test]
fn explicit_extension_target_takes_only_compatible_files() -> Result<(), String> {
    for (target, file, takes) in [
        ("generated/*.mjs", "generated/owner.ts", false),
        ("generated/*.mjs", "generated/owner.mts", true),
        ("generated/*.mjs", "generated/owner.mjs", true),
        ("generated/*.cjs", "generated/owner.cts", true),
        ("generated/*.cjs", "generated/owner.mts", false),
        ("generated/*.js", "generated/owner.tsx", true),
        ("generated/*.js", "generated/owner.mts", false),
        ("generated/*.jsx", "generated/owner.tsx", true),
        ("generated/*.jsx", "generated/owner.ts", false),
        ("generated/*.ts", "generated/owner.ts", true),
        ("generated/*.ts", "generated/owner.tsx", false),
        ("generated/*.mts", "generated/owner.mjs", false),
    ] {
        let root = temp_dir("fallback-explicit-extension");
        write(&root, "src/owner.ts", "export function owner() {}");
        write(&root, file, "export function owner() {}");
        let map = fallback_map(&root, &format!(r#"["{target}","src/*"]"#))?;
        // An incompatible same-stem file is not provably absent either:
        // the walk stops rather than crediting `src/owner.ts`.
        assert_eq!(
            resolved(&map, "@/owner").as_deref(),
            takes.then_some(file),
            "{target} beside {file}"
        );
        // Alone, the incompatible file is simply not the target.
        let map = fallback_map(&root, &format!(r#"["{target}"]"#))?;
        assert_eq!(
            resolved(&map, "@/owner").as_deref(),
            takes.then_some(file),
            "single {target} beside {file}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(())
}

/// Under `node16`/`nodenext` an ES-module importer does not
/// extension-search `generated/owner`; a CommonJS importer does. The
/// importer's format is not modeled, so an extensionless match that has
/// a later target stays unresolved.
#[test]
fn extensionless_match_with_a_later_target_waits_on_a_known_resolution() -> Result<(), String> {
    for (options, credited) in [
        (r#""moduleResolution":"bundler","#, true),
        (r#""moduleResolution":"node10","#, true),
        (r#""module":"commonjs","#, true),
        ("", true),
        (r#""moduleResolution":"NodeNext","#, false),
        (r#""moduleResolution":"node16","#, false),
        (r#""module":"nodenext","#, false),
        (r#""module":"node18","#, false),
        (r#""moduleResolution":"somethingnew","#, false),
    ] {
        let root = temp_dir("fallback-esm-mode");
        write(&root, "generated/owner.ts", "export function owner() {}");
        write(&root, "src/owner.ts", "export function owner() {}");
        let config = |targets: &str| {
            format!(
                r#"{{"compilerOptions":{{{options}"baseUrl":".","paths":{{"@/*":{targets}}}}}}}"#
            )
        };
        write(
            &root,
            "tsconfig.json",
            &config(r#"["generated/*","src/*.js"]"#),
        );
        let map = load_alias_map(&root).ok_or("the config must load")?;
        assert_eq!(
            resolved(&map, "@/owner").as_deref(),
            credited.then_some("generated/owner.ts"),
            "{options}"
        );
        // A target written with an extension resolves in both formats.
        write(
            &root,
            "tsconfig.json",
            &config(r#"["generated/*.js","src/*.js"]"#),
        );
        let map = load_alias_map(&root).ok_or("the config must load")?;
        assert_eq!(
            resolved(&map, "@/owner").as_deref(),
            Some("generated/owner.ts"),
            "explicit {options}"
        );
        // So does the last target: no later one could be the answer.
        write(&root, "tsconfig.json", &config(r#"["src/*"]"#));
        let map = load_alias_map(&root).ok_or("the config must load")?;
        assert_eq!(
            resolved(&map, "@/owner").as_deref(),
            Some("src/owner.ts"),
            "single {options}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(())
}

/// `tsc` normalizes `\` to `/` after substitution, so a captured `a\b`
/// names `generated/a/b` on every host. Reading it as one file name
/// would rule the first target out and credit the later one.
#[test]
fn backslash_in_a_fallback_substitution_is_a_separator() -> Result<(), String> {
    let root = temp_dir("fallback-backslash");
    write(&root, "generated/a/b.ts", "export function b() {}");
    write(&root, "src/b.ts", "export function b() {}");
    let map = fallback_map(&root, r#"["generated/*","src/b"]"#)?;
    assert_eq!(
        resolved(&map, r"@/a\b").as_deref(),
        Some("generated/a/b.ts")
    );
    let map = fallback_map(&root, r#"["generated\\a\\*","src/*"]"#)?;
    assert_eq!(resolved(&map, "@/b").as_deref(), Some("generated/a/b.ts"));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// A candidate listed only in another letter case is a file a
/// case-insensitive host opens first. It must not be skipped in favour
/// of a lower-priority extension or a later target.
#[test]
fn case_variant_candidate_keeps_the_target_unresolved() -> Result<(), String> {
    let root = temp_dir("fallback-case-competitor");
    write(&root, "generated/Owner.ts", "export function owner() {}");
    write(&root, "generated/owner.js", "export function owner() {}");
    write(&root, "src/owner.ts", "export function owner() {}");
    for targets in [r#"["generated/*"]"#, r#"["generated/*","src/*"]"#] {
        let map = fallback_map(&root, targets)?;
        assert_eq!(resolved(&map, "@/owner"), None, "{targets}");
    }
    let _ = std::fs::remove_dir_all(&root);
    // A directory in another letter case, a directory-index candidate.
    let root = temp_dir("fallback-case-directory");
    write(&root, "generated/Owner/index.ts", "export {}");
    write(&root, "generated/owner.js", "export function owner() {}");
    let map = fallback_map(&root, r#"["generated/*"]"#)?;
    assert_eq!(resolved(&map, "@/owner"), None);
    let _ = std::fs::remove_dir_all(&root);
    // The target's directory exists only in another letter case and
    // holds nothing for the import: a case-insensitive host lists it and
    // a case-sensitive one reports it missing. Neither may fall through.
    let root = temp_dir("fallback-case-empty-directory");
    write(&root, "Generated/unrelated.ts", "export {}");
    write(&root, "src/owner.ts", "export function owner() {}");
    let map = fallback_map(&root, r#"["generated/*","src/*"]"#)?;
    assert_eq!(resolved(&map, "@/owner"), None);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// The fallback answer depends on files the workspace index never
/// lists. Creating one at an earlier target must move the cache digest,
/// or cached facts would keep crediting the later target.
#[test]
fn cache_digest_follows_the_listings_a_fallback_walk_reads() -> Result<(), String> {
    let root = temp_dir("fallback-digest");
    write(&root, "src/owner.ts", "export function owner() {}");
    write(&root, "src/deep/owner.ts", "export function owner() {}");
    write(&root, "unrelated/other.ts", "export {}");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{
                "@/*":["generated/*","src/*"],
                "owner":["exact/owner","src/owner"],
                "plain/*":["src/*"]}}}"#,
    );
    let digest = || -> Result<(u64, u64), String> {
        Ok(load_alias_map(&root)
            .ok_or("the config must load")?
            .cache_digest())
    };
    let cold = digest()?;
    assert_eq!(cold, digest()?, "an unchanged tree keeps its digest");
    // Outside every earlier target: not read by any walk.
    write(&root, "unrelated/more.generated.ts", "export {}");
    write(&root, "src/more.generated.ts", "export {}");
    assert_eq!(cold, digest()?);
    let mut seen = vec![cold];
    for file in [
        "generated/owner.generated.ts",
        "generated/deep/owner.d.ts",
        "exact/owner.generated.ts",
        "exact/owner/index.d.ts",
    ] {
        write(&root, file, "export {}");
        let next = digest()?;
        assert!(!seen.contains(&next), "{file} must move the digest");
        seen.push(next);
    }
    std::fs::remove_file(root.join("generated/owner.generated.ts"))
        .map_err(|err| err.to_string())?;
    assert!(!seen.contains(&digest()?), "a removal moves it too");
    // A nested config's fallback listings reach the root digest through
    // the nested fingerprint.
    write(
        &root,
        "pkg/tsconfig.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./generated/*","./src/*"]}}}"#,
    );
    write(&root, "pkg/src/owner.ts", "export {}");
    let files = [PathBuf::from("pkg/src/owner.ts")];
    let before = nested_configs_fingerprint(&root, &files);
    write(&root, "pkg/generated/owner.generated.ts", "export {}");
    assert_ne!(before, nested_configs_fingerprint(&root, &files));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// Past the entry budget the listings are not fingerprinted, so every
/// fallback list stays unresolved while single targets are unaffected.
#[test]
fn oversized_fallback_listing_withholds_fallback_lists() -> Result<(), String> {
    let root = temp_dir("fallback-budget");
    write(&root, "src/owner.ts", "export function owner() {}");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["generated/*","src/*"],"one/*":["src/*"]}}}"#,
    );
    let mut map = load_alias_map(&root).ok_or("the config must load")?;
    assert!(!map.fallback_withheld);
    assert_eq!(resolved(&map, "@/owner").as_deref(), Some("src/owner.ts"));
    map.fallback_withheld = true;
    assert_eq!(resolved(&map, "@/owner"), None);
    assert_eq!(resolved(&map, "one/owner").as_deref(), Some("src/owner.ts"));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn literal_key_fallback_and_no_base_url_follow_the_same_walk() -> Result<(), String> {
    let root = temp_dir("fallback-literal");
    write(&root, "src/owner.ts", "export function owner() {}");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"owner":["./generated/owner.ts","./src/owner.ts"],"bad":["generated/owner.ts","./src/owner.ts"]}}}"#,
    );
    let map = load_alias_map(&root).ok_or("the no-baseUrl config must load")?;
    assert_eq!(resolved(&map, "owner").as_deref(), Some("src/owner.ts"));
    // Without `baseUrl`, `tsc` rejects the non-relative first target
    // (TS5090); the walk ends there instead of skipping it.
    assert_eq!(resolved(&map, "bad"), None);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn ambiguous_two_files_fails_closed() -> Result<(), String> {
    let root = temp_dir("ambiguous");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    write(&root, "src/owner.ts", "export function owner() {}");
    write(&root, "src/owner.tsx", "export function owner() {}");

    let map = load_alias_map(&root).ok_or("should parse")?;
    // Two matching extensions → fail-closed
    assert!(map.resolve("@/owner").is_none());
    Ok(())
}

/// A lone modern-suffix file must resolve through the alias, and the
/// resolved path must be that exact file. Pinned literally so removing a
/// suffix from `unique_file_for` fails the assertion.
#[test]
fn modern_suffixes_resolve_to_their_unique_file() -> Result<(), String> {
    for (label, relative) in [
        ("mts", "src/owner.mts"),
        ("cts", "src/owner.cts"),
        ("mjs", "src/owner.mjs"),
        ("cjs", "src/owner.cjs"),
    ] {
        let root = temp_dir(label);
        write(
            &root,
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
        );
        write(&root, relative, "export function owner() {}");

        let map = load_alias_map(&root).ok_or("should parse")?;
        let resolved = map
            .resolve("@/owner")
            .ok_or_else(|| format!("{label} alias must resolve"))?;
        assert_eq!(
            resolved.to_string_lossy().replace('\\', "/"),
            relative,
            "{label} alias must resolve to the exact workspace file"
        );
    }
    Ok(())
}

/// Two-match negative: when BOTH modern suffixes exist for one alias
/// base, resolution must fail closed rather than picking a suffix by
/// list order. This is the "always-suffix" wrong behavior this control
/// rejects — an implementation that always returns the first candidate
/// would resolve instead of returning `None`.
#[test]
fn two_modern_suffix_matches_fail_closed() -> Result<(), String> {
    for (label, first, second) in [
        ("mts-cts", "src/owner.mts", "src/owner.cts"),
        ("mjs-cjs", "src/owner.mjs", "src/owner.cjs"),
        ("ts-mts", "src/owner.ts", "src/owner.mts"),
    ] {
        let root = temp_dir(label);
        write(
            &root,
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
        );
        write(&root, first, "export function owner() {}");
        write(&root, second, "export function owner() {}");

        let map = load_alias_map(&root).ok_or("should parse")?;
        assert!(
            map.resolve("@/owner").is_none(),
            "{first} and {second} both match @/owner; resolution must fail closed"
        );
    }
    Ok(())
}

/// A near-miss suffix is not an alias candidate: only `owner.mts` exists,
/// so the alias resolves to it. A `.mtsx` sibling must NOT create a
/// second match and must NOT be substituted for `.mts`.
#[test]
fn near_miss_suffix_is_not_an_alias_candidate() -> Result<(), String> {
    let root = temp_dir("near-miss");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    write(&root, "src/owner.mts", "export function owner() {}");
    write(&root, "src/owner.mtsx", "export function owner() {}");

    let map = load_alias_map(&root).ok_or("should parse")?;
    let resolved = map.resolve("@/owner").ok_or("should resolve")?;
    assert_eq!(
        resolved.to_string_lossy().replace('\\', "/"),
        "src/owner.mts",
        "a .mtsx near-miss must not be an alias candidate or resolve the alias"
    );
    Ok(())
}

#[test]
fn no_matching_file_returns_none() -> Result<(), String> {
    let root = temp_dir("no-file");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );

    let map = load_alias_map(&root).ok_or("should parse")?;
    assert!(map.resolve("@/nonexistent").is_none());
    Ok(())
}

#[test]
fn relative_specifier_returns_none() -> Result<(), String> {
    let root = temp_dir("relative");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{}}}"#,
    );
    let map = load_alias_map(&root).ok_or("should parse")?;
    assert!(map.resolve("./owner").is_none());
    assert!(map.resolve("../owner").is_none());
    Ok(())
}

/// `.` / `..` are relative specifiers (#4546, #4638 review): even a
/// `paths` key spelled `..` never routes them through alias resolution.
#[test]
fn bare_dot_specifiers_are_relative_not_aliases() -> Result<(), String> {
    let root = temp_dir("relative-dots");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"..":["src/calc"],".":["src/calc"],"@calc":["src/calc"]}}}"#,
    );
    write(&root, "src/calc.ts", "export const calc = 1;\n");
    let map = load_alias_map(&root).ok_or("should parse")?;
    assert!(map.resolve("@calc").is_some(), "control alias must resolve");
    assert!(map.resolve("..").is_none());
    assert!(map.resolve(".").is_none());
    Ok(())
}

#[test]
fn empty_map_returns_none() {
    let map = TsAliasMap::default();
    assert!(map.resolve("@/owner").is_none());
    assert!(map.is_empty());
}

#[test]
fn jsconfig_json_used_as_fallback() -> Result<(), String> {
    let root = temp_dir("jsconfig");
    write(
        &root,
        "jsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    write(&root, "src/owner.ts", "export function owner() {}");

    let map = load_alias_map(&root).ok_or("should parse jsconfig.json")?;
    assert!(map.resolve("@/owner").is_some());
    Ok(())
}

#[test]
fn tsconfig_json_takes_priority_over_jsconfig_json() -> Result<(), String> {
    let root = temp_dir("priority");
    // tsconfig has empty paths; jsconfig has the alias
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{}}}"#,
    );
    write(
        &root,
        "jsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    write(&root, "src/owner.ts", "export function owner() {}");

    let map = load_alias_map(&root).ok_or("should parse tsconfig.json")?;
    // tsconfig takes priority and has no @/* entry → None
    assert!(map.resolve("@/owner").is_none());
    Ok(())
}

#[test]
fn parent_dir_base_url_escapes_root_and_fails_closed() -> Result<(), String> {
    let root = temp_dir("dotdot-base-url");
    // A `..` baseUrl reaches a sibling directory of the workspace root.
    // Before hardening, the in-root-existence check credited the file
    // via a component-wise `strip_prefix`; it must now fail closed.
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":"..","paths":{"@/*":["sibling/*"]}}}"#,
    );
    write(&root, "../sibling/owner.ts", "export function owner() {}");

    let map = load_alias_map(&root).ok_or("should parse")?;
    assert!(
        map.resolve("@/owner").is_none(),
        "a `..` baseUrl must not credit files outside the workspace root"
    );
    Ok(())
}

#[test]
fn parent_dir_specifier_capture_fails_closed() -> Result<(), String> {
    let root = temp_dir("dotdot-capture");
    // A captured `../` group from the specifier must not steer the
    // candidate outside the workspace root (or smuggle an in-root file
    // through a traversal segment).
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    write(&root, "src/lib.ts", "export function lib() {}");
    write(&root, "owner.ts", "export function owner() {}");

    let map = load_alias_map(&root).ok_or("should parse")?;
    assert!(
        map.resolve("@/../owner").is_none(),
        "a captured `..` group must fail closed, not credit a traversal path"
    );
    Ok(())
}

#[test]
fn absolute_base_url_fails_closed_with_named_cause() -> Result<(), String> {
    let root = temp_dir("absolute-base-url");
    // The trimmed absolute baseUrl would collide with a REAL in-root
    // directory on some platforms (`abs/base` below); resolution must
    // not silently credit it.
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":"/abs/base","paths":{"@/*":["*"]}}}"#,
    );
    write(&root, "abs/base/owner.ts", "export function owner() {}");

    let map = load_alias_map(&root).ok_or("should parse")?;
    assert!(
        map.base_url_absolute(),
        "an absolute baseUrl must be flagged for the named limitation"
    );
    assert!(
        map.resolve("@/owner").is_none(),
        "an absolute baseUrl must fail closed instead of trimming into a wrong in-root path"
    );
    Ok(())
}

#[test]
fn relative_base_url_unaffected_by_hardening() -> Result<(), String> {
    let root = temp_dir("relative-base-url-ok");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":"./src","paths":{"@/*":["*"]}}}"#,
    );
    write(&root, "src/owner.ts", "export function owner() {}");

    let map = load_alias_map(&root).ok_or("should parse")?;
    assert!(!map.base_url_absolute());
    let resolved = map
        .resolve("@/owner")
        .ok_or("relative baseUrl must still resolve")?;
    let resolved_str = resolved.to_string_lossy().replace('\\', "/");
    assert_eq!(resolved_str, "src/owner.ts");
    Ok(())
}

// ── JSONC (#4549) ─────────────────────────────────────────────────────

#[test]
fn jsonc_line_comment_endings_preserve_alias_resolution() -> Result<(), String> {
    for filename in ["tsconfig.json", "jsconfig.json"] {
        for (label, ending) in [("lf", "\n"), ("crlf", "\r\n"), ("cr", "\r")] {
            let root = temp_dir(&format!("jsonc-{filename}-{label}"));
            fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
            let config = "{ // config\n\"compilerOptions\": {\"baseUrl\": \".\",\"paths\": {\"@owner\": [\"src/owner\"]}, // paths\n}, // options\n} // eof".replace('\n', ending);
            fs::write(root.join(filename), config).map_err(|err| err.to_string())?;
            fs::write(root.join("src/owner.ts"), "export const owner = 1;")
                .map_err(|err| err.to_string())?;

            let (map, error, gap) = load_alias_map_with_read_error(&root);
            assert!(error.is_none(), "{filename}/{label}: {error:?}");
            assert!(gap.is_none(), "{filename}/{label}: {gap:?}");
            let map = map.ok_or_else(|| format!("{filename}/{label} must parse"))?;
            assert_eq!(map.resolve("@owner"), Some(PathBuf::from("src/owner.ts")));
            assert!(map.resolve("@other").is_none());
            fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

/// `tsc --init`-shaped config: line comments, a block comment, and
/// trailing commas. The alias must resolve exactly as the strict
/// equivalent does.
#[test]
fn jsonc_tsconfig_with_comments_and_trailing_commas_resolves() -> Result<(), String> {
    let root = temp_dir("jsonc-resolves");
    write(
        &root,
        "tsconfig.json",
        "{\n  // Visit https://aka.ms/tsconfig to read more\n  /* Language and Environment */\n  \"compilerOptions\": {\n    \"target\": \"es2016\", /* Set the JS language version. */\n    \"baseUrl\": \".\", // anchor\n    \"paths\": {\n      \"@/*\": [\"src/*\",],\n    },\n  },\n}\n",
    );
    write(&root, "src/owner.ts", "export function owner() {}");
    let (map, err, gap) = load_alias_map_with_read_error(&root);
    assert!(err.is_none(), "no read error expected");
    assert!(
        gap.is_none(),
        "JSONC config must not produce a gap: {gap:?}"
    );
    let map = map.ok_or("JSONC config should parse")?;
    let resolved = map.resolve("@/owner").ok_or("should resolve")?;
    assert_eq!(
        resolved.to_string_lossy().replace('\\', "/"),
        "src/owner.ts"
    );
    Ok(())
}

#[test]
fn strip_jsonc_drops_leading_byte_order_mark() -> Result<(), String> {
    let out = strip_jsonc("\u{feff}{ // bom\n \"a\": 1, }")?;
    let value: serde_json::Value = serde_json::from_str(&out).map_err(|e| e.to_string())?;
    assert_eq!(value, serde_json::json!({ "a": 1 }));
    // Only a LEADING mark is dropped; one inside a string is content.
    let inner = strip_jsonc("{ \"a\": \"\u{feff}x\" }")?;
    assert!(inner.contains('\u{feff}'));
    Ok(())
}

#[test]
fn bom_prefixed_tsconfig_resolves_aliases() -> Result<(), String> {
    let root = temp_dir("bom");
    write(
        &root,
        "tsconfig.json",
        "\u{feff}{\"compilerOptions\":{\"baseUrl\":\".\",\"paths\":{\"@calc\":[\"src/calc\"]}}}",
    );
    write(&root, "src/calc.ts", "export const calc = 1;\n");
    let map = load_alias_map(&root).ok_or("a BOM-prefixed tsconfig must parse")?;
    assert!(map.resolve("@calc").is_some());
    Ok(())
}

#[test]
fn strip_jsonc_removes_line_and_block_comments() -> Result<(), String> {
    let out = strip_jsonc("{ // line\n \"a\": /* block\n spans */ 1 }")?;
    let value: serde_json::Value = serde_json::from_str(&out).map_err(|e| e.to_string())?;
    assert_eq!(value, serde_json::json!({ "a": 1 }));
    Ok(())
}

#[test]
fn strip_jsonc_removes_trailing_commas_before_close() -> Result<(), String> {
    let out = strip_jsonc("{ \"a\": [1, 2, /* c */ ], \"b\": {\"c\": 3,\n // x\n },\n}")?;
    let value: serde_json::Value = serde_json::from_str(&out).map_err(|e| e.to_string())?;
    assert_eq!(value, serde_json::json!({ "a": [1, 2], "b": { "c": 3 } }));
    Ok(())
}

/// Comment-looking and comma-looking text inside string literals is data,
/// including after an escaped quote.
#[test]
fn strip_jsonc_preserves_string_contents() -> Result<(), String> {
    let text = r#"{"@/*": ["src/*"], "u": "http://x/*y*/", "q": "a\"// b,}", "e": "c\\"}"#;
    let out = strip_jsonc(text)?;
    assert_eq!(out, text, "no byte outside a comment may change");
    let value: serde_json::Value = serde_json::from_str(&out).map_err(|e| e.to_string())?;
    assert_eq!(value["u"], "http://x/*y*/");
    assert_eq!(value["q"], "a\"// b,}");
    assert_eq!(value["e"], "c\\");
    Ok(())
}

/// Lexical damage fails closed instead of guessing where the comment or
/// string was meant to end.
#[test]
fn strip_jsonc_fails_closed_on_unterminated_comment_or_string() {
    assert_eq!(
        strip_jsonc("{ \"a\": 1 /* never closed }"),
        Err("unterminated block comment")
    );
    assert_eq!(strip_jsonc("{ /*/ }"), Err("unterminated block comment"));
    assert_eq!(
        strip_jsonc("{ \"a\": \"open }"),
        Err("unterminated string literal")
    );
}

/// An unterminated block comment in tsconfig.json yields the typed
/// unparseable gap and still blocks the jsconfig.json fallback.
#[test]
fn unterminated_block_comment_fails_closed_as_unparseable() {
    let root = temp_dir("jsonc-unterminated");
    write(
        &root,
        "tsconfig.json",
        "{ /* open\n \"compilerOptions\": {\"baseUrl\":\".\",\"paths\":{\"@/*\":[\"src/*\"]}} }",
    );
    write(
        &root,
        "jsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    );
    let (map, err, gap) = load_alias_map_with_read_error(&root);
    assert!(map.is_none() && err.is_none());
    assert_eq!(
        gap,
        Some(TsAliasMapLoadGap::ConfigUnparseable {
            config: "tsconfig.json",
            detail: "unterminated block comment".to_string(),
        })
    );
}

/// Lone commas that are not trailing (`[,1]`, `{,}` with content, `,,`)
/// are not "fixed" — they still reach the strict parser and fail.
#[test]
fn strip_jsonc_leaves_non_trailing_comma_errors_for_the_parser() -> Result<(), String> {
    for bad in ["[,1]", "[1,,2]", "{\"a\":1,,}"] {
        let out = strip_jsonc(bad)?;
        assert!(
            serde_json::from_str::<serde_json::Value>(&out).is_err(),
            "{bad:?} must stay malformed after normalization, got {out:?}"
        );
    }
    Ok(())
}

// ── `..` in a nested config's own template (#18068) ───────────────────

#[test]
fn nested_config_template_climbing_to_a_sibling_directory_resolves() -> Result<(), String> {
    // radashi layout: `tests/tsconfig.json` maps the package's own name to
    // `../src/mod.ts`. `tsc` anchors the template at `tests/` and applies the
    // `..` lexically, which names `src/mod.ts` inside the workspace.
    let root = temp_dir("nested-template-parent");
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"selfpkg":["./src/mod.ts"]}}}"#,
    );
    write(
        &root,
        "tests/tsconfig.json",
        r#"{"compilerOptions":{"paths":{"selfpkg":["../src/mod.ts"],"@/*":["../src/*"],"outside":["../../outside/mod.ts"]}}}"#,
    );
    write(&root, "src/mod.ts", "export * from './owner.ts';\n");
    write(&root, "src/owner.ts", "export function owner() {}\n");
    let map = load_alias_map(&root).ok_or("the root config should parse")?;
    let nested = map
        .nested_for(&root.join("tests"))
        .map_err(|()| "the tests config must compile")?;
    assert_eq!(resolved(&nested, "selfpkg").as_deref(), Some("src/mod.ts"));
    assert_eq!(
        resolved(&nested, "@/owner").as_deref(),
        Some("src/owner.ts")
    );
    // A template that climbs above the workspace root still fails closed.
    assert_eq!(resolved(&nested, "outside"), None);
    // A `..` captured from the specifier is never applied, even when the
    // template's own `..` is.
    assert_eq!(resolved(&nested, "@/../src/owner"), None);
    let _ = fs::remove_dir_all(&root);
    Ok(())
}
