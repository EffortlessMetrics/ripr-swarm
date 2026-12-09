#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::*;

fn reach<'a>(
    sources: &'a HashMap<String, &'a String>,
    changed: &[&str],
    names: &[&str],
) -> GapReach<'a> {
    GapReach::new(
        sources,
        &changed
            .iter()
            .map(|path| path.to_string())
            .collect::<Vec<_>>(),
        names.iter().map(|name| name.to_string()),
        None,
        Path::new("/nonexistent-root"),
        false,
    )
}

fn files(entries: &[(&str, &str)]) -> (Vec<(String, String)>, ()) {
    (
        entries
            .iter()
            .map(|(path, source)| (path.to_string(), source.to_string()))
            .collect(),
        (),
    )
}

fn check(entries: &[(&str, &str)], changed: &[&str], names: &[&str], gap: &str) -> bool {
    let (owned, ()) = files(entries);
    let sources: HashMap<String, &String> = owned
        .iter()
        .map(|(path, source)| (path.clone(), source))
        .collect();
    reach(&sources, changed, names).may_reach(Path::new(gap))
}

#[test]
fn an_unrelated_gap_file_cannot_reach_the_diff() {
    let entries = [
        (
            "test/a.test.ts",
            "import { x } from '../src/x';\nimport vitest from 'vitest';\n",
        ),
        ("src/x.ts", "export const x = 1;\n"),
        ("src/changed.ts", "export function changedFn() {}\n"),
    ];
    assert!(!check(
        &entries,
        &["src/changed.ts"],
        &["changedFn"],
        "test/a.test.ts"
    ));
}

#[test]
fn a_direct_or_transitive_import_of_a_changed_file_reaches() {
    let entries = [
        ("test/a.test.ts", "import { h } from './helper';\n"),
        (
            "test/helper.ts",
            "export { changedFn as h } from '../src/changed';\n",
        ),
        ("src/changed.ts", "export function changedFn() {}\n"),
    ];
    assert!(check(&entries, &["src/changed.ts"], &[], "test/a.test.ts"));
}

#[test]
fn a_barrel_reaches_the_changed_file_it_re_exports() {
    let entries = [
        ("test/a.test.ts", "import { x } from '../src';\n"),
        ("src/index.ts", "export * from './changed';\n"),
        ("src/changed.ts", "export function changedFn() {}\n"),
    ];
    assert!(check(&entries, &["src/changed.ts"], &[], "test/a.test.ts"));
}

#[test]
fn an_owner_name_in_the_closure_reaches_without_a_resolved_import() {
    let entries = [("test/a.test.ts", "globalThis.changedFn();\n")];
    assert!(check(
        &entries,
        &["src/changed.ts"],
        &["changedFn"],
        "test/a.test.ts"
    ));
}

#[test]
fn unresolved_computed_and_opaque_loading_keeps_the_gap() {
    let unresolved = [("test/a.test.ts", "import x from './missing';\n")];
    assert!(check(&unresolved, &["src/c.ts"], &[], "test/a.test.ts"));
    let computed = [("test/a.test.ts", "const m = await import(name);\n")];
    assert!(check(&computed, &["src/c.ts"], &[], "test/a.test.ts"));
    let glob = [(
        "test/a.test.ts",
        "const m = import.meta.glob('../src/*.ts');\n",
    )];
    assert!(check(&glob, &["src/c.ts"], &[], "test/a.test.ts"));
    let aliased = [("test/a.test.ts", "import x from '~/thing';\n")];
    assert!(check(&aliased, &["src/c.ts"], &[], "test/a.test.ts"));
}

#[test]
fn spaced_and_commented_loader_calls_are_followed() {
    let entries = [
        ("test/a.test.ts", "const m = require ('../src/changed');\n"),
        (
            "test/b.test.ts",
            "const m = await import /* lazy */ ('../src/changed');\n",
        ),
        ("test/c.test.ts", "const m = require\n(name);\n"),
        (
            "test/d.test.ts",
            "import x from /* c */ '../src/changed';\n",
        ),
        ("src/changed.ts", "export default function tier() {}\n"),
    ];
    for gap in [
        "test/a.test.ts",
        "test/b.test.ts",
        "test/c.test.ts",
        "test/d.test.ts",
    ] {
        assert!(check(&entries, &["src/changed.ts"], &[], gap), "{gap}");
    }
}

#[test]
fn a_concatenated_specifier_is_computed_not_its_leading_literal() {
    for source in [
        "const m = require('../src/' + name);\n",
        "const m = await import(\"./fixtures/\" /* c */ + n);\n",
    ] {
        assert_eq!(module_specifiers(source), None, "{source}");
    }
    assert_eq!(
        module_specifiers("require('../src/a', opts); import('./b')\n"),
        Some(vec!["../src/a".to_string(), "./b".to_string()]),
    );
    let entries = [
        ("test/a.test.ts", "const m = require('../src/' + name);\n"),
        ("src/index.ts", "export {};\n"),
        ("src/changed.ts", "export default function tier() {}\n"),
    ];
    assert!(check(&entries, &["src/changed.ts"], &[], "test/a.test.ts"));
}

#[test]
fn esm_emitted_extensions_resolve_to_the_typescript_source() {
    let entries = [
        ("test/a.test.ts", "import { x } from '../src/changed.js';\n"),
        ("src/changed.ts", "export const x = 1;\n"),
    ];
    assert!(check(&entries, &["src/changed.ts"], &[], "test/a.test.ts"));
}

#[test]
fn a_cross_language_consumer_disables_scoping() {
    let (owned, ()) = files(&[("test/a.test.ts", "import vitest from 'vitest';\n")]);
    let sources: HashMap<String, &String> = owned
        .iter()
        .map(|(path, source)| (path.clone(), source))
        .collect();
    let scoped = GapReach::new(
        &sources,
        &["src/c.ts".to_string()],
        std::iter::empty(),
        None,
        Path::new("/nonexistent-root"),
        true,
    );
    assert!(scoped.may_reach(Path::new("test/a.test.ts")));
}

fn temp_root(label: &str) -> Result<std::path::PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-gap-reach-{label}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("temp dir: {err}"))?;
    Ok(dir)
}

#[test]
fn resolution_config_that_remaps_imports_disables_scoping() -> Result<(), String> {
    for (label, file, text, hides) in [
        (
            "pkg-extends",
            "tsconfig.json",
            r#"{"extends": "@scope/tsconfig", "include": ["src"]}"#,
            true,
        ),
        (
            "rel-extends",
            "tsconfig.json",
            r#"{"extends": "./base.json"}"#,
            true,
        ),
        (
            "escaped-extends",
            "tsconfig.json",
            r#"{"\u0065xtends": "@scope/tsconfig"}"#,
            true,
        ),
        (
            "array-extends",
            "tsconfig.json",
            r#"{"extends": ["@scope/tsconfig"]}"#,
            true,
        ),
        (
            "commented-extends",
            "tsconfig.json",
            r#"{"extends" /* comment */ : "@scope/tsconfig",}"#,
            true,
        ),
        (
            "paths",
            "packages/a/tsconfig.json",
            r#"{"compilerOptions": {"paths": {"x": ["./y"]}}}"#,
            true,
        ),
        (
            "escaped-paths",
            "tsconfig.json",
            r#"{"compilerOptions": {"\u0070aths": {"x": ["./y"]}}}"#,
            true,
        ),
        (
            "escaped-unrelated-key",
            "tsconfig.json",
            r#"{"\u0069nclude": ["src"]}"#,
            false,
        ),
        (
            "unparseable-config",
            "tsconfig.json",
            r#"{"compilerOptions": {"paths": "#,
            true,
        ),
        (
            "base-url",
            "tsconfig.json",
            r#"{"compilerOptions": {"baseUrl": "."}}"#,
            true,
        ),
        (
            "root-dirs",
            "tsconfig.json",
            r#"{"compilerOptions": {"rootDirs": ["a", "b"]}}"#,
            true,
        ),
        (
            "jest-dirs",
            "package.json",
            r#"{"jest": {"moduleDirectories": ["src"]}}"#,
            true,
        ),
        (
            "plain",
            "package.json",
            r#"{"name": "x", "scripts": {}}"#,
            false,
        ),
        (
            "vitest-alias",
            "vitest.config.ts",
            "export default { resolve: { alias: { lib: './src' } } };",
            true,
        ),
        (
            "babel-resolver",
            "babel.config.js",
            "module.exports = { plugins: [['module-resolver', { root: ['./src'] }]] };",
            true,
        ),
        (
            "babelrc",
            ".babelrc",
            r#"{"plugins": [["module-resolver", {"alias": {"u": "./src"}}]]}"#,
            true,
        ),
        (
            "plugin-alias-import",
            "vite.config.ts",
            "import a from '@rollup/plugin-alias';\nexport default { plugins: [a({})] };",
            true,
        ),
        (
            "lint-rule-named-alias",
            "vite.config.ts",
            "export default { lint: { rules: { 'typescript/no-this-alias': 'error' } } };",
            false,
        ),
        (
            "alias-key-after-lint-rule",
            "vite.config.ts",
            "export default { lint: { 'no-this-alias': 'error' }, resolve: { alias: { a: './b' } } };",
            true,
        ),
        (
            "plain-tsconfig",
            "tsconfig.json",
            r#"{"compilerOptions": {"strict": true}}"#,
            false,
        ),
        (
            "plain-vitest",
            "vitest.config.ts",
            "export default { test: { globals: true } };",
            false,
        ),
    ] {
        let root = temp_root(label)?;
        let path = root.join(file);
        let parent = path.parent().ok_or("config path has a parent")?;
        std::fs::create_dir_all(parent).map_err(|err| format!("dirs: {err}"))?;
        std::fs::write(&path, text).map_err(|err| format!("write config: {err}"))?;
        assert_eq!(
            {
                let hiding = resolution_config_hides_imports(&root, None);
                hiding.everywhere || !hiding.dirs.is_empty()
            },
            hides,
            "{label}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(())
}

#[test]
fn a_nested_package_tsconfig_remaps_only_its_own_directory() -> Result<(), String> {
    let root = temp_root("nested-extends")?;
    let nested = root.join("runtime-tests/node");
    std::fs::create_dir_all(&nested).map_err(|err| format!("dirs: {err}"))?;
    std::fs::write(
        nested.join("tsconfig.json"),
        r#"{"extends": "../../tsconfig.base.json"}"#,
    )
    .map_err(|err| format!("write config: {err}"))?;
    let hiding = resolution_config_hides_imports(&root, None);
    assert!(!hiding.everywhere);
    assert_eq!(hiding.dirs, vec!["runtime-tests/node".to_string()]);

    let entries = [
        ("test/a.test.ts", "import { x } from '../src/x';\n"),
        ("src/x.ts", "export const x = 1;\n"),
        ("src/changed.ts", "export function changedFn() {}\n"),
        ("runtime-tests/node/b.test.ts", "export const y = 1;\n"),
    ];
    let (owned, ()) = files(&entries);
    let sources: HashMap<String, &String> = owned
        .iter()
        .map(|(path, source)| (path.clone(), source))
        .collect();
    let reach = GapReach::new(
        &sources,
        &["src/changed.ts".to_string()],
        std::iter::empty(),
        None,
        &root,
        false,
    );
    assert!(!reach.may_reach(Path::new("test/a.test.ts")));
    assert!(reach.may_reach(Path::new("runtime-tests/node/b.test.ts")));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn a_loaded_root_map_exempts_only_the_configs_it_was_compiled_from() -> Result<(), String> {
    // #12760: `paths` without `baseUrl` loads a root map while scoping
    // stays on, so the exemption must be bound to the selected config.
    let root = temp_root("selected-config-identity")?;
    let write = |name: &str, text: &str| {
        std::fs::write(root.join(name), text).map_err(|err| format!("write {name}: {err}"))
    };
    let load =
        || super::super::tsconfig::load_alias_map(&root).ok_or("the root alias map must load");
    let entries = [
        ("test/a.test.ts", "import { helper } from 'lib/changed';\n"),
        ("src/changed.ts", "export function changedFn() {}\n"),
    ];
    let (owned, ()) = files(&entries);
    let sources: HashMap<String, &String> = owned
        .iter()
        .map(|(path, source)| (path.clone(), source))
        .collect();
    let reaches = |map: &TsAliasMap| {
        GapReach::new(
            &sources,
            &["src/changed.ts".to_string()],
            std::iter::empty(),
            Some(map),
            &root,
            false,
        )
        .may_reach(Path::new("test/a.test.ts"))
    };

    write(
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json","include":["src"]}"#,
    )?;
    write(
        "tsconfig.base.json",
        r#"{"compilerOptions":{"paths":{"@app/*":["./src/*"]}}}"#,
    )?;
    let map = load()?;
    let hiding = resolution_config_hides_imports(&root, Some(&map));
    assert!(!hiding.everywhere && hiding.dirs.is_empty());
    assert!(
        !reaches(&map),
        "no key of the loaded map owns `lib/changed`, so the gap is unrelated"
    );

    // A sibling project config can map the same specifier onto the change.
    for sibling in ["tsconfig.spec.json", "jsconfig.json"] {
        write(
            sibling,
            r#"{"compilerOptions":{"paths":{"lib/*":["./src/*"]}}}"#,
        )?;
        let map = load()?;
        assert!(
            resolution_config_hides_imports(&root, Some(&map)).everywhere,
            "{sibling} was not loaded and must keep the disclosure"
        );
        assert!(reaches(&map), "{sibling}");
        std::fs::remove_file(root.join(sibling)).map_err(|err| format!("rm: {err}"))?;
    }

    // A followed base whose `paths` the selected config replaced is not
    // stated by the map either.
    write(
        "tsconfig.json",
        r#"{"extends":"./tsconfig.base.json","compilerOptions":{"paths":{"@app/*":["./src/*"]}}}"#,
    )?;
    write(
        "tsconfig.base.json",
        r#"{"compilerOptions":{"paths":{"lib/*":["./src/*"]}}}"#,
    )?;
    let map = load()?;
    assert!(resolution_config_hides_imports(&root, Some(&map)).everywhere);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn an_inherited_base_url_keeps_the_disclosure_for_a_modeled_config() -> Result<(), String> {
    // The base is not named `tsconfig*.json`, so the scan never reads
    // its `baseUrl` directly; the map that modeled the chain has to say
    // that bare specifiers can resolve under an anchor it does not model.
    let root = temp_root("inherited-base-url")?;
    std::fs::create_dir_all(root.join("configs")).map_err(|err| format!("dirs: {err}"))?;
    let write = |name: &str, text: &str| {
        std::fs::write(root.join(name), text).map_err(|err| format!("write {name}: {err}"))
    };
    write(
        "tsconfig.json",
        r#"{"extends":"./configs/options.json","compilerOptions":{"paths":{"@app/*":["./src/*"]}}}"#,
    )?;
    write(
        "configs/options.json",
        r#"{"compilerOptions":{"strict":true}}"#,
    )?;
    let map = super::super::tsconfig::load_alias_map(&root).ok_or("the chain must load")?;
    assert!(map.models_config(&root.join("tsconfig.json")));
    let hiding = resolution_config_hides_imports(&root, Some(&map));
    assert!(!hiding.everywhere && hiding.dirs.is_empty());

    write(
        "configs/options.json",
        r#"{"compilerOptions":{"baseUrl":"../src"}}"#,
    )?;
    let map = super::super::tsconfig::load_alias_map(&root).ok_or("the chain must load")?;
    assert!(map.models_config(&root.join("tsconfig.json")));
    assert!(resolution_config_hides_imports(&root, Some(&map)).everywhere);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn a_self_import_a_paths_key_claims_but_cannot_resolve_may_reach() -> Result<(), String> {
    let root = temp_root("self-import-claimed")?;
    for dir in ["src", "public"] {
        std::fs::create_dir_all(root.join(dir)).map_err(|err| format!("dirs: {err}"))?;
    }
    let write = |name: &str, text: &str| {
        std::fs::write(root.join(name), text).map_err(|err| format!("write {name}: {err}"))
    };
    write(
        "package.json",
        r#"{"name": "widget", "exports": {"./pricing": "./public/pricing.ts"}}"#,
    )?;
    write("public/pricing.ts", "export default function run() {}\n")?;
    // Two files at the alias target: the key owns the import, but the
    // map cannot say which file it names.
    write("src/pricing.ts", "export default function run() {}\n")?;
    write("src/pricing.js", "export default function run() {}\n")?;
    let entries = [
        ("test/a.test.ts", "import run from 'widget/pricing';\n"),
        ("public/pricing.ts", "export default function run() {}\n"),
        ("src/pricing.ts", "export default function run() {}\n"),
    ];
    let (owned, ()) = files(&entries);
    let sources: HashMap<String, &String> = owned
        .iter()
        .map(|(path, source)| (path.clone(), source))
        .collect();
    let reaches = |map: &TsAliasMap| {
        GapReach::new(
            &sources,
            &["src/pricing.ts".to_string()],
            std::iter::empty(),
            Some(map),
            &root,
            false,
        )
        .may_reach(Path::new("test/a.test.ts"))
    };

    // Control: no key claims the specifier, so the manifest export is
    // the only target and it does not reach the change.
    write(
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"@app/*":["./src/*"]}}}"#,
    )?;
    let map = super::super::tsconfig::load_alias_map(&root).ok_or("the config must load")?;
    assert!(!reaches(&map));

    write(
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"widget/pricing":["./src/pricing"]}}}"#,
    )?;
    let map = super::super::tsconfig::load_alias_map(&root).ok_or("the config must load")?;
    assert!(map.paths_key_matches("widget/pricing"));
    assert!(map.resolve("widget/pricing").is_none());
    assert!(reaches(&map));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn a_referenced_sibling_project_is_exempt_only_when_the_map_compiled_it() -> Result<(), String> {
    let root = temp_root("referenced-sibling-identity")?;
    let write = |name: &str, text: &str| {
        std::fs::write(root.join(name), text).map_err(|err| format!("write {name}: {err}"))
    };
    write(
        "tsconfig.json",
        r#"{"files":[],"references":[{"path":"./tsconfig.app.json"},{"path":"./tsconfig.node.json"}]}"#,
    )?;
    write(
        "tsconfig.app.json",
        r#"{"compilerOptions":{"paths":{"@app/*":["./src/*"]}},"include":["src"]}"#,
    )?;
    write("tsconfig.node.json", r#"{"include":["vite.config.ts"]}"#)?;
    let map =
        super::super::tsconfig::load_alias_map(&root).ok_or("the solution-style root must load")?;
    let hiding = resolution_config_hides_imports(&root, Some(&map));
    assert!(!hiding.everywhere && hiding.dirs.is_empty());

    // A project config nobody references is not part of the map.
    write(
        "tsconfig.spec.json",
        r#"{"compilerOptions":{"paths":{"lib/*":["./src/*"]}}}"#,
    )?;
    let map = super::super::tsconfig::load_alias_map(&root)
        .ok_or("the solution-style root must still load")?;
    assert!(resolution_config_hides_imports(&root, Some(&map)).everywhere);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

fn check_in(root: &Path, entries: &[(&str, &str)], changed: &[&str], gap: &str) -> bool {
    let (owned, ()) = files(entries);
    let sources: HashMap<String, &String> = owned
        .iter()
        .map(|(path, source)| (path.clone(), source))
        .collect();
    GapReach::new(
        &sources,
        &changed
            .iter()
            .map(|path| path.to_string())
            .collect::<Vec<_>>(),
        std::iter::empty(),
        None,
        root,
        false,
    )
    .may_reach(Path::new(gap))
}

#[test]
fn a_self_import_follows_exports_only_into_workspace_sources() -> Result<(), String> {
    let entries = [
        ("test/a.test.ts", "import { j } from 'pkg/jsx';\n"),
        ("src/changed.ts", "export function changedFn() {}\n"),
    ];
    let write = |label: &str, manifest: &str| -> Result<std::path::PathBuf, String> {
        let root = temp_root(label)?;
        std::fs::write(root.join("package.json"), manifest)
            .map_err(|err| format!("write manifest: {err}"))?;
        Ok(root)
    };
    // Build output is not a scanned source: the import relates nothing.
    let built = write(
        "self-built",
        r#"{"name": "pkg", "exports": {"./jsx": {"import": "./dist/jsx.js"}}}"#,
    )?;
    assert!(!check_in(
        &built,
        &entries,
        &["src/changed.ts"],
        "test/a.test.ts"
    ));
    // An exports target that is a changed source reaches it.
    let source = write(
        "self-source",
        r#"{"name": "pkg", "exports": {"./jsx": "./src/changed.ts"}}"#,
    )?;
    assert!(check_in(
        &source,
        &entries,
        &["src/changed.ts"],
        "test/a.test.ts"
    ));
    // No exports map, no entry for the subpath, or a pattern keeps the gap.
    for (label, manifest) in [
        ("self-none", r#"{"name": "pkg", "main": "dist/index.js"}"#),
        (
            "self-missing",
            r#"{"name": "pkg", "exports": {".": "./dist/index.js"}}"#,
        ),
        (
            "self-pattern",
            r#"{"name": "pkg", "exports": {"./*": "./dist/*.js"}}"#,
        ),
    ] {
        let root = write(label, manifest)?;
        assert!(
            check_in(&root, &entries, &["src/changed.ts"], "test/a.test.ts"),
            "{label}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
    let _ = std::fs::remove_dir_all(&built);
    let _ = std::fs::remove_dir_all(&source);
    Ok(())
}

/// Label, files written under the root, whether imports are hidden.
type ChainCase<'a> = (&'a str, &'a [(&'a str, &'a str)], bool);

#[test]
fn a_workspace_extends_chain_hides_imports_only_when_it_remaps() -> Result<(), String> {
    // (label, files, scanned tsconfig, hides)
    let cases: [ChainCase; 10] = [
        (
            "plain-base",
            &[
                (
                    "tsconfig.spec.json",
                    r#"{"extends": "./tsconfig.base.json"}"#,
                ),
                (
                    "tsconfig.base.json",
                    r#"{"compilerOptions": {"strict": true}}"#,
                ),
            ],
            false,
        ),
        (
            "base-paths",
            &[
                (
                    "tsconfig.spec.json",
                    r#"{"extends": "./tsconfig.base.json"}"#,
                ),
                (
                    "tsconfig.base.json",
                    r#"{"compilerOptions": {"paths": {"x": ["./y"]}}}"#,
                ),
            ],
            true,
        ),
        (
            "second-link-base-url",
            &[
                ("tsconfig.spec.json", r#"{"extends": "./mid"}"#),
                ("mid.json", r#"{"extends": "./tsconfig.base.json"}"#),
                (
                    "tsconfig.base.json",
                    r#"{"compilerOptions": {"baseUrl": "."}}"#,
                ),
            ],
            true,
        ),
        (
            "missing-base",
            &[("tsconfig.spec.json", r#"{"extends": "./gone.json"}"#)],
            true,
        ),
        (
            "unreadable-base",
            &[
                (
                    "tsconfig.spec.json",
                    r#"{"extends": "./tsconfig.base.json"}"#,
                ),
                ("tsconfig.base.json", "{ not json"),
            ],
            true,
        ),
        (
            "package-base",
            &[("tsconfig.spec.json", r#"{"extends": "@scope/tsconfig"}"#)],
            true,
        ),
        (
            "scanned-reference",
            &[
                ("tsconfig.json", r#"{"references": [{"path": "./lib"}]}"#),
                (
                    "lib/tsconfig.json",
                    r#"{"compilerOptions": {"strict": true}}"#,
                ),
            ],
            false,
        ),
        (
            "sibling-reference-through-parent",
            &[
                (
                    "packages/a/tsconfig.json",
                    r#"{"references": [{"path": "../b"}]}"#,
                ),
                (
                    "packages/b/tsconfig.json",
                    r#"{"compilerOptions": {"strict": true}}"#,
                ),
            ],
            false,
        ),
        (
            "reference-above-root",
            &[(
                "tsconfig.json",
                r#"{"references": [{"path": "../outside"}]}"#,
            )],
            true,
        ),
        (
            "missing-reference",
            &[("tsconfig.json", r#"{"references": [{"path": "./gone"}]}"#)],
            true,
        ),
    ];
    for (label, entries, hides) in cases {
        let root = temp_root(label)?;
        for (file, text) in entries {
            let path = root.join(file);
            let parent = path.parent().ok_or("config path has a parent")?;
            std::fs::create_dir_all(parent).map_err(|err| format!("dirs: {err}"))?;
            std::fs::write(&path, text).map_err(|err| format!("write config: {err}"))?;
        }
        let hiding = resolution_config_hides_imports(&root, None);
        assert_eq!(
            hiding.everywhere || !hiding.dirs.is_empty(),
            hides,
            "{label}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(())
}

#[test]
fn a_build_output_export_follows_the_source_the_adapter_resolves() -> Result<(), String> {
    let root = temp_root("self-mirror")?;
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("dirs: {err}"))?;
    for (file, text) in [
        (
            "package.json",
            r#"{"name": "pkg", "exports": {".": "./dist/index.js"}}"#,
        ),
        ("tsconfig.json", r#"{"compilerOptions": {"strict": true}}"#),
        ("src/index.ts", "export function changedFn() {}\n"),
    ] {
        std::fs::write(root.join(file), text).map_err(|err| format!("write: {err}"))?;
    }
    let entries = [
        ("test/a.test.ts", "import { changedFn } from 'pkg';\n"),
        ("src/index.ts", "export function changedFn() {}\n"),
    ];
    let (owned, ()) = files(&entries);
    let sources: HashMap<String, &String> = owned
        .iter()
        .map(|(path, source)| (path.clone(), source))
        .collect();
    let workspace: Vec<std::path::PathBuf> = entries
        .iter()
        .map(|(path, _)| std::path::PathBuf::from(path))
        .collect();
    let packages = super::super::workspace_packages::WorkspacePackages::discover(&root, &workspace);
    let map = TsAliasMap::workspace_packages_only(&root, packages);
    let reach = GapReach::new(
        &sources,
        &["src/index.ts".to_string()],
        std::iter::empty(),
        Some(&map),
        &root,
        false,
    );
    assert!(reach.may_reach(Path::new("test/a.test.ts")));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
