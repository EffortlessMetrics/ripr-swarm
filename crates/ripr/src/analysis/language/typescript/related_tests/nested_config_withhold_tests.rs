#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
//! Per-package resolution (#12754): an importer whose nearest
//! `tsconfig.json` / `jsconfig.json` declares its own `paths` resolves
//! through that config, never the workspace-root map, with or without a
//! `baseUrl` (#12760). No expect/unwrap: every fallible step maps its error
//! into the `String` verdict (no-panic-family policy).
use super::super::tsconfig::load_alias_map;
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(label: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system time: {err}"))?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ripr-ts-withhold-{label}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("create_dir_all({}): {err}", dir.display()))?;
    Ok(dir)
}

fn write(root: &Path, name: &str, content: &str) -> Result<(), String> {
    let path = root.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create_dir_all({}): {err}", parent.display()))?;
    }
    std::fs::write(&path, content).map_err(|err| format!("write({}): {err}", path.display()))
}

fn cleanup(root: &Path) {
    let _ = std::fs::remove_dir_all(root);
}

/// Shared disagreeing-config fixture: root `paths {"@/*": ["shared/*"]}`
/// plus `packages/a` with its own `paths {"@/*": [...]}` and a
/// same-named `owner.ts` in both trees.
fn disagreeing_fixture(nested_config_body: &str) -> Result<PathBuf, String> {
    let root = temp_dir("disagree")?;
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["shared/*"]}}}"#,
    )?;
    write(&root, "shared/owner.ts", "export function owner() {}")?;
    write(&root, "packages/a/tsconfig.json", nested_config_body)?;
    write(
        &root,
        "packages/a/src/owner.ts",
        "export function owner() {}",
    )?;
    write(
        &root,
        "packages/a/src/consumer.test.ts",
        "import { owner } from '@/owner';\ntest('uses owner', () => { owner(); });\n",
    )?;
    Ok(root)
}

/// A nested config WITH `baseUrl` declaring the same `@/*` key owns its
/// importers: `@/owner` from package a resolves through the package map to
/// the package's own file, never the same-named root `shared/owner`.
#[test]
fn nested_config_with_base_url_resolves_to_the_package_owner() -> Result<(), String> {
    let root =
        disagreeing_fixture(r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#)?;
    let map = load_alias_map(&root).ok_or("root tsconfig must load")?;
    let resolved = normalized_relative_import_module(
        Path::new("packages/a/src/consumer.test.ts"),
        "@/owner",
        Some(&map),
        Some(&root),
    );
    cleanup(&root);
    match resolved.as_deref() {
        Some("packages/a/src/owner") => Ok(()),
        other => Err(format!(
            "@/owner from package a must resolve to the package owner, got {other:?}"
        )),
    }
}

/// With no root config at all, a package-only `paths` config still
/// resolves its own importers (the map is carried by the package table).
#[test]
fn package_only_config_resolves_without_a_root_config() -> Result<(), String> {
    let root = temp_dir("package-only")?;
    write(
        &root,
        "packages/a/tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
    )?;
    write(
        &root,
        "packages/a/src/owner.ts",
        "export function owner() {}",
    )?;
    let map = TsAliasMap::workspace_packages_only(
        &root,
        super::super::workspace_packages::WorkspacePackages::default(),
    );
    let resolved = normalized_relative_import_module(
        Path::new("packages/a/src/consumer.test.ts"),
        "@/owner",
        Some(&map),
        Some(&root),
    );
    // A sibling package without a config must not borrow package a's map.
    let sibling = normalized_relative_import_module(
        Path::new("packages/b/src/consumer.test.ts"),
        "@/owner",
        Some(&map),
        Some(&root),
    );
    cleanup(&root);
    if resolved.as_deref() != Some("packages/a/src/owner") {
        return Err(format!("package a must resolve @/owner, got {resolved:?}"));
    }
    if sibling.is_some() {
        return Err(format!("package b has no config, got {sibling:?}"));
    }
    Ok(())
}

/// A package config that inherits `paths` or `baseUrl` through a relative
/// in-workspace `extends` resolves (an inherited `baseUrl` at its
/// declaring config); a base outside the workspace, an unparseable config,
/// and a directory where both `tsconfig.json` and `jsconfig.json` declare
/// `paths` stay unresolved rather than guessing.
#[test]
fn nested_config_fails_closed_when_it_cannot_be_modeled_exactly() -> Result<(), String> {
    let check = |label: &str, files: &[(&str, &str)]| -> Result<Option<String>, String> {
        let root = temp_dir(label)?;
        write(
            &root,
            "tsconfig.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["shared/*"]}}}"#,
        )?;
        write(&root, "shared/owner.ts", "export function owner() {}")?;
        write(
            &root,
            "packages/a/src/owner.ts",
            "export function owner() {}",
        )?;
        for (name, body) in files {
            write(&root, name, body)?;
        }
        let map = load_alias_map(&root).ok_or("root tsconfig must load")?;
        let resolved = normalized_relative_import_module(
            Path::new("packages/a/src/consumer.test.ts"),
            "@/owner",
            Some(&map),
            Some(&root),
        );
        cleanup(&root);
        Ok(resolved)
    };
    let inherited = check(
        "same-dir-extends",
        &[
            (
                "packages/a/tsconfig.json",
                r#"{"extends":"./tsconfig.base.json"}"#,
            ),
            (
                "packages/a/tsconfig.base.json",
                r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
            ),
        ],
    )?;
    if inherited.as_deref() != Some("packages/a/src/owner") {
        return Err(format!(
            "same-directory extends must resolve, got {inherited:?}"
        ));
    }
    let cross = check(
        "cross-dir-extends",
        &[
            (
                "packages/a/tsconfig.json",
                r#"{"extends":"../tsconfig.base.json","compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
            ),
            (
                "packages/tsconfig.base.json",
                r#"{"compilerOptions":{"baseUrl":"."}}"#,
            ),
            ("packages/src/owner.ts", "export function owner() {}"),
        ],
    )?;
    // #11204: the inherited `baseUrl` stays anchored at the base that
    // declares it (`packages/`), as `tsc` resolves it, not at the
    // extending package directory.
    if cross.as_deref() != Some("packages/src/owner") {
        return Err(format!(
            "cross-directory extends must resolve at the base anchor, got {cross:?}"
        ));
    }
    let escaping = check(
        "escaping-extends",
        &[(
            "packages/a/tsconfig.json",
            r#"{"extends":"../../../outside.json","compilerOptions":{"paths":{"@/*":["src/*"]}}}"#,
        )],
    )?;
    let unparseable = check(
        "unparseable",
        &[(
            "packages/a/tsconfig.json",
            r#"{"compilerOptions":{"paths":"#,
        )],
    )?;
    let both = check(
        "both-declare",
        &[
            (
                "packages/a/tsconfig.json",
                r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
            ),
            (
                "packages/a/jsconfig.json",
                r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["lib/*"]}}}"#,
            ),
        ],
    )?;
    for (label, verdict) in [
        ("extends base outside the workspace", escaping),
        ("unparseable config", unparseable),
        ("tsconfig.json + jsconfig.json both declaring", both),
    ] {
        if verdict.is_some() {
            return Err(format!(
                "{label} must stay unresolved (no root-map credit), got {verdict:?}"
            ));
        }
    }
    Ok(())
}

/// `"paths": null` still owns the package's importers: the root map must
/// not credit its same-named file (review on #13696).
#[test]
fn null_package_paths_never_borrow_the_root_map() -> Result<(), String> {
    let root = disagreeing_fixture(r#"{"compilerOptions":{"baseUrl":".","paths":null}}"#)?;
    let map = load_alias_map(&root).ok_or("root tsconfig must load")?;
    let resolved = normalized_relative_import_module(
        Path::new("packages/a/src/consumer.test.ts"),
        "@/owner",
        Some(&map),
        Some(&root),
    );
    cleanup(&root);
    match resolved {
        None => Ok(()),
        Some(module) => Err(format!(
            "paths:null must not resolve via root, got {module}"
        )),
    }
}

/// When the package config cannot be compiled, a workspace package name
/// the root map does not own still resolves through the package table.
#[test]
fn unavailable_package_config_keeps_workspace_package_names() -> Result<(), String> {
    // A package-name base could supply the `baseUrl` that anchors these
    // templates, so the config cannot be compiled exactly.
    let root = disagreeing_fixture(
        r#"{"extends":"@acme/tsconfig","compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
    )?;
    write(
        &root,
        "packages/util/package.json",
        r#"{"name":"@acme/util","main":"src/index.ts"}"#,
    )?;
    write(
        &root,
        "packages/util/src/index.ts",
        "export function util() {}",
    )?;
    let files = vec![PathBuf::from("packages/util/src/index.ts")];
    let packages = super::super::workspace_packages::WorkspacePackages::discover(&root, &files);
    let map = load_alias_map(&root)
        .ok_or("root tsconfig must load")?
        .with_workspace_packages(packages);
    let importer = Path::new("packages/a/src/consumer.test.ts");
    let package =
        normalized_relative_import_module(importer, "@acme/util", Some(&map), Some(&root));
    let aliased = normalized_relative_import_module(importer, "@/owner", Some(&map), Some(&root));
    cleanup(&root);
    if package.as_deref() != Some("packages/util/src/index") {
        return Err(format!(
            "workspace package must still resolve, got {package:?}"
        ));
    }
    if aliased.is_some() {
        return Err(format!(
            "root-claimed alias must stay withheld, got {aliased:?}"
        ));
    }
    // A package-name key in the unusable package config shadows the
    // workspace package: the import stays unresolved.
    let root = disagreeing_fixture(
        r#"{"extends":"@acme/tsconfig","compilerOptions":{"paths":{"@acme/*":["./local/*"]}}}"#,
    )?;
    write(
        &root,
        "packages/util/package.json",
        r#"{"name":"@acme/util","main":"src/index.ts"}"#,
    )?;
    write(
        &root,
        "packages/util/src/index.ts",
        "export function util() {}",
    )?;
    let packages = super::super::workspace_packages::WorkspacePackages::discover(&root, &files);
    let map = load_alias_map(&root)
        .ok_or("root tsconfig must load")?
        .with_workspace_packages(packages);
    let shadowed =
        normalized_relative_import_module(importer, "@acme/util", Some(&map), Some(&root));
    cleanup(&root);
    if shadowed.is_some() {
        return Err(format!(
            "a package-config key shadowing the package name must withhold, got {shadowed:?}"
        ));
    }
    Ok(())
}

/// #11204: the common monorepo layout — a package config that only
/// extends a shared base two directories up — resolves through the base's
/// own `baseUrl` anchor (the shared root), not the package directory.
#[test]
fn package_extending_a_shared_base_resolves_at_the_base_anchor() -> Result<(), String> {
    let root = disagreeing_fixture(r#"{"extends":"../../tsconfig.base.json"}"#)?;
    write(
        &root,
        "tsconfig.base.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["packages/a/src/*"]}}}"#,
    )?;
    let map = load_alias_map(&root).ok_or("root tsconfig must load")?;
    let resolved = normalized_relative_import_module(
        Path::new("packages/a/src/consumer.test.ts"),
        "@/owner",
        Some(&map),
        Some(&root),
    );
    cleanup(&root);
    match resolved.as_deref() {
        Some("packages/a/src/owner") => Ok(()),
        other => Err(format!(
            "expected the base-anchored package owner, got {other:?}"
        )),
    }
}

/// A nested config with `paths` but NO `baseUrl` (TS 4.1+, #12760)
/// resolves its `./`-relative templates against its own directory, so
/// `@/owner` from package a names the package's file, never the
/// same-named root `shared/owner`.
#[test]
fn nested_config_without_base_url_resolves_to_the_package_owner() -> Result<(), String> {
    let root = disagreeing_fixture(r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#)?;
    let map = load_alias_map(&root).ok_or("root tsconfig must load")?;
    // Absolute importer spelling exercises the same walk as the
    // workspace-relative one.
    let importer = root.join("packages/a/src/consumer.test.ts");
    let resolved = normalized_relative_import_module(&importer, "@/owner", Some(&map), Some(&root));
    cleanup(&root);
    match resolved.as_deref() {
        Some("packages/a/src/owner") => Ok(()),
        other => Err(format!(
            "@/owner from package a must resolve to the package owner, got {other:?}"
        )),
    }
}

/// `tsc` rejects a non-relative template when no `baseUrl` is set
/// (TS5090). The nested key still owns the import: it stays unresolved
/// and is never handed to the root map.
#[test]
fn nested_non_relative_template_without_base_url_stays_withheld() -> Result<(), String> {
    let root = disagreeing_fixture(r#"{"compilerOptions":{"paths":{"@/*":["src/*"]}}}"#)?;
    let map = load_alias_map(&root).ok_or("root tsconfig must load")?;
    let resolved = normalized_relative_import_module(
        Path::new("packages/a/src/consumer.test.ts"),
        "@/owner",
        Some(&map),
        Some(&root),
    );
    cleanup(&root);
    match resolved {
        None => Ok(()),
        Some(module) => Err(format!(
            "a template tsc rejects must not resolve anywhere, got {module}"
        )),
    }
}

/// Root fallback is exactly today's behavior when no nearer config
/// declares `paths`: no nested config at all, a nested config without
/// `paths`, and an importer that does not live under the nested config.
#[test]
fn root_map_applies_without_nested_paths_declaration() -> Result<(), String> {
    // Case 1: no nested config — the classic single-root shape.
    let root = temp_dir("single-root")?;
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["shared/*"]}}}"#,
    )?;
    write(&root, "shared/owner.ts", "export function owner() {}")?;
    write(
        &root,
        "packages/a/src/consumer.test.ts",
        "import { owner } from '@/owner';\n",
    )?;
    let map = load_alias_map(&root).ok_or("root tsconfig must load")?;
    let resolved = normalized_relative_import_module(
        Path::new("packages/a/src/consumer.test.ts"),
        "@/owner",
        Some(&map),
        Some(&root),
    );
    cleanup(&root);
    if resolved.as_deref() != Some("shared/owner") {
        return Err(format!(
            "single-root shape must resolve through the root map, got {resolved:?}"
        ));
    }

    // Case 2: a nested config that declares no `paths` changes nothing.
    let root = temp_dir("nested-no-paths")?;
    write(
        &root,
        "tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["shared/*"]}}}"#,
    )?;
    write(&root, "shared/owner.ts", "export function owner() {}")?;
    write(
        &root,
        "packages/a/tsconfig.json",
        r#"{"compilerOptions":{"baseUrl":".","strict":true}}"#,
    )?;
    write(
        &root,
        "packages/a/src/consumer.test.ts",
        "import { owner } from '@/owner';\n",
    )?;
    let map = load_alias_map(&root).ok_or("root tsconfig must load")?;
    let resolved = normalized_relative_import_module(
        Path::new("packages/a/src/consumer.test.ts"),
        "@/owner",
        Some(&map),
        Some(&root),
    );
    cleanup(&root);
    if resolved.as_deref() != Some("shared/owner") {
        return Err(format!(
            "a nested config without paths must keep the root fallback, got {resolved:?}"
        ));
    }

    // Case 3: the importer lives at the root while a nested config
    // disagrees elsewhere — the nearest declaring config is the root one.
    let root =
        disagreeing_fixture(r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#)?;
    write(
        &root,
        "tests/root.test.ts",
        "import { owner } from '@/owner';\n",
    )?;
    let map = load_alias_map(&root).ok_or("root tsconfig must load")?;
    let resolved = normalized_relative_import_module(
        Path::new("tests/root.test.ts"),
        "@/owner",
        Some(&map),
        Some(&root),
    );
    cleanup(&root);
    if resolved.as_deref() != Some("shared/owner") {
        return Err(format!(
            "a root-level importer must keep the root fallback, got {resolved:?}"
        ));
    }
    Ok(())
}

/// The withhold is scoped to root-claimed non-relative specifiers: a
/// relative import from under a disagreeing nested config still resolves
/// lexically.
#[test]
fn relative_imports_unaffected_under_nested_config() -> Result<(), String> {
    let root =
        disagreeing_fixture(r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#)?;
    let map = load_alias_map(&root).ok_or("root tsconfig must load")?;
    let resolved = normalized_relative_import_module(
        Path::new("packages/a/src/consumer.test.ts"),
        "./owner",
        Some(&map),
        Some(&root),
    );
    cleanup(&root);
    if resolved.as_deref() != Some("packages/a/src/owner") {
        return Err(format!(
            "a relative import must resolve lexically despite the nested config, got {resolved:?}"
        ));
    }
    Ok(())
}

/// The withhold never fires for an importer outside the workspace root:
/// no nested in-root config can own it, so the root fallback applies even
/// when the importer's own directory declares `paths`.
#[test]
fn outside_root_importer_keeps_root_fallback() -> Result<(), String> {
    let root =
        disagreeing_fixture(r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#)?;
    // A directory outside the workspace root with its own declaring
    // config; the importer lives there, not under `root`.
    let outside = temp_dir("outside-root")?;
    write(
        &outside,
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"@/*":["./src/*"]}}}"#,
    )?;
    let map = load_alias_map(&root).ok_or("root tsconfig must load")?;
    let resolved = normalized_relative_import_module(
        &outside.join("src/consumer.test.ts"),
        "@/owner",
        Some(&map),
        Some(&root),
    );
    cleanup(&root);
    cleanup(&outside);
    if resolved.as_deref() != Some("shared/owner") {
        return Err(format!(
            "an importer outside the root must keep the root fallback, got {resolved:?}"
        ));
    }
    Ok(())
}
