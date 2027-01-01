#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::*;

struct Fixture(PathBuf);

impl Fixture {
    fn new(label: &str) -> Result<Self, String> {
        super::super::tests::ts_unique_tempdir(label).map(Self)
    }

    fn write(&self, file: &str, source: &str) -> Result<(), String> {
        super::super::tests::ts_write_file(&self.0.join(file), source)
    }

    fn check(&self, file: &str, source: &str) -> Option<EffectResolutionGap> {
        limitation(Path::new(file), &[import(source)], None, &self.0)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn import(source: &str) -> TypeScriptImport {
    TypeScriptImport {
        source: source.to_owned(),
        imported: Some("Effect".into()),
        local: "Effect".into(),
        namespace: false,
    }
}

fn config(source: &str) -> AliasCheck {
    runner_aliases(Path::new("vitest.config.ts"), source)
}

#[test]
fn literal_runner_replacements_withhold_package_identity() {
    for key in ["effect", "effect/Effect", "@effect", "@effect/vitest"] {
        assert_eq!(
            config(&format!(
                "export default {{ resolve: {{ alias: {{ {key:?}: './fake.ts' }} }} }};"
            )),
            AliasCheck::Remapped,
            "object alias {key}"
        );
        assert_eq!(
            config(&format!(
                "export default {{ resolve: {{ alias: [{{ find: {key:?}, replacement: './fake.ts' }}] }} }};"
            )),
            AliasCheck::Remapped,
            "array alias {key}"
        );
    }
    assert_eq!(
        config("export default { test: { alias: { effect: './fake.ts' } } };"),
        AliasCheck::Remapped
    );
    assert_eq!(
        config(r#"export default { resolve: { alias: { "\u0065ffect": './fake.ts' } } };"#),
        AliasCheck::Remapped
    );
}

#[test]
fn unrelated_literal_aliases_remain_usable_with_dynamic_replacement_paths() {
    let source = r#"
        import { fileURLToPath } from 'node:url';
        import { defineConfig as config } from 'vitest/config';
        export default config({
            resolve: { alias: {
                '@effect-corpus/version': fileURLToPath(new URL('./version.ts', import.meta.url)),
                'effectful': './other.ts',
                '@effect/vitest-extra': './another.ts'
            } },
            test: { include: ['cases/**/*.test.ts'], setupFiles: ['./setup.ts'] }
        });
    "#;
    assert_eq!(config(source), AliasCheck::Clear);
    assert_eq!(
        config(
            "import * as v from 'vite'; export default v.defineConfig({ resolve: { alias: [{ find: '@effect-corpus/version', replacement: makePath() }] } });"
        ),
        AliasCheck::Clear
    );
    assert_eq!(
        config("import { defineProject } from 'vitest/config'; export default defineProject({});"),
        AliasCheck::Clear
    );
    // Vite's string-alias matcher accepts equality or `find + '/'`.
    // An empty find does not match either bare Effect package spelling.
    assert_eq!(
        config("export default { resolve: { alias: { '': './root' } } };"),
        AliasCheck::Clear
    );
    assert_eq!(
        config("export default { resolve: { alias: [{ find: '', replacement: './root' }] } };"),
        AliasCheck::Clear
    );
}

#[test]
fn regex_dynamic_and_computed_aliases_are_unknown() {
    for alias in [
        "aliases",
        "makeAliases()",
        "[{ find: /^effect/, replacement: './fake.ts' }]",
        "[{ find: /^unrelated/, replacement: './other.ts' }]",
        "[{ find: aliasName, replacement: './fake.ts' }]",
        "{ ...aliases }",
        "{ [aliasName]: './fake.ts' }",
        "{ get unrelated() { return './fake.ts'; } }",
        "[...aliases]",
    ] {
        assert_eq!(
            config(&format!(
                "export default {{ resolve: {{ alias: {alias} }} }};"
            )),
            AliasCheck::Unknown,
            "alias {alias}"
        );
    }
}

#[test]
fn unmodeled_config_composition_cannot_silently_hide_aliases() {
    for source in [
        "export default externalConfig;",
        "export default { ...externalConfig };",
        "export default { resolve: externalResolve };",
        "export default { __proto__: externalConfig };",
        "export default { plugins: [rewriteImports()] };",
        "export default { test: { projects: ['./package/vitest.config.ts'] } };",
        "import { defineConfig } from 'vitest/config'; export default defineConfig(() => ({ resolve: { alias: { effect: './fake.ts' } } }));",
        "import { defineConfig } from 'other/config'; export default defineConfig({});",
        "const config = {}; config.resolve = other; export default config;",
        "export default mergeConfig(base, {});",
        "module.exports = require('./external-config');",
        "export default {",
    ] {
        assert_eq!(config(source), AliasCheck::Unknown, "{source}");
    }
    assert_eq!(config("export default { plugins: [] };"), AliasCheck::Clear);
}

#[test]
fn tsconfig_paths_claim_the_import_even_without_an_enabled_alias_map() -> Result<(), String> {
    let fixture = Fixture::new("effect-resolution-paths")?;
    fixture.write("src/owner.ts", "")?;
    for (key, source) in [
        ("effect", "effect"),
        ("effect/*", "effect/Effect"),
        ("@effect/vitest", "@effect/vitest"),
        ("*", "effect"),
    ] {
        fixture.write(
            "tsconfig.json",
            &format!(r#"{{"compilerOptions":{{"paths":{{{key:?}:["./fake.ts"]}}}}}}"#),
        )?;
        let gap = fixture
            .check("src/owner.ts", source)
            .ok_or_else(|| format!("missing identity refusal for {key}"))?;
        assert_eq!(gap.reason, "effect_import_remapped");
        assert_eq!(gap.config, Some(fixture.0.join("tsconfig.json")));
    }
    Ok(())
}

#[test]
fn unrelated_paths_and_runtime_corpus_alias_pass_together() -> Result<(), String> {
    let fixture = Fixture::new("effect-resolution-unrelated")?;
    fixture.write("cases/owner.ts", "")?;
    fixture.write(
        "tsconfig.json",
        r#"{"compilerOptions":{"moduleResolution":"NodeNext","paths":{"@effect-corpus/version":["./version.ts"]}}}"#,
    )?;
    fixture.write(
        "vitest.config.ts",
        "import { defineConfig } from 'vitest/config'; export default defineConfig({ resolve: { alias: { '@effect-corpus/version': fileURLToPath(new URL('./version.ts', import.meta.url)) } } });",
    )?;
    assert_eq!(fixture.check("cases/owner.ts", "effect"), None);
    assert_eq!(fixture.check("cases/owner.ts", "@effect/vitest"), None);
    Ok(())
}

#[test]
fn nearest_package_paths_replace_the_root_map() -> Result<(), String> {
    let fixture = Fixture::new("effect-resolution-nearest")?;
    fixture.write("packages/app/src/owner.ts", "")?;
    fixture.write(
        "tsconfig.json",
        r#"{"compilerOptions":{"paths":{"effect":["./fake.ts"]}}}"#,
    )?;
    fixture.write(
        "packages/app/tsconfig.json",
        r#"{"compilerOptions":{"paths":{"unrelated":["./other.ts"]}}}"#,
    )?;
    let map = super::super::tsconfig::load_alias_map(&fixture.0);
    assert!(map.is_some(), "root paths map is the adversarial control");
    assert_eq!(
        limitation(
            Path::new("packages/app/src/owner.ts"),
            &[import("effect")],
            map.as_ref(),
            &fixture.0,
        ),
        None
    );
    fixture.write(
        "packages/app/tsconfig.json",
        r#"{"compilerOptions":{"paths":{"effect":["./fake.ts"]}}}"#,
    )?;
    assert!(
        fixture
            .check("packages/app/src/owner.ts", "effect")
            .is_some()
    );
    Ok(())
}

#[test]
fn inherited_paths_use_the_native_config_authority() -> Result<(), String> {
    let fixture = Fixture::new("effect-resolution-extends")?;
    fixture.write("src/owner.ts", "")?;
    fixture.write(
        "tsconfig.base.json",
        r#"{"compilerOptions":{"paths":{"effect":["./fake.ts"]}}}"#,
    )?;
    fixture.write("tsconfig.json", r#"{"extends":"./tsconfig.base.json"}"#)?;
    assert_eq!(
        fixture
            .check("src/owner.ts", "effect")
            .map(|gap| gap.reason),
        Some("effect_import_remapped")
    );
    fixture.write(
        "tsconfig.json",
        r#"{"extends":"unobservable-package-config"}"#,
    )?;
    assert_eq!(
        fixture
            .check("src/owner.ts", "effect")
            .map(|gap| gap.reason),
        Some("effect_resolution_config_unresolved")
    );
    Ok(())
}

#[test]
fn unrelated_own_paths_do_not_clear_an_unobservable_extends_chain() -> Result<(), String> {
    let fixture = Fixture::new("effect-resolution-unknown-effective-config")?;
    fixture.write("packages/app/src/owner.ts", "")?;
    let config_dir = fixture.0.join("packages/app");
    let root_map = TsAliasMap::workspace_packages_only(
        &fixture.0,
        super::super::workspace_packages::WorkspacePackages::default(),
    );
    for extends in [r#""external-config""#, r#""./missing.json""#, r#"{}"#] {
        fixture.write(
            "packages/app/tsconfig.json",
            &format!(
                r#"{{"extends":{extends},"compilerOptions":{{"paths":{{"unrelated":["./other.ts"]}}}}}}"#
            ),
        )?;
        if root_map.nested_for(&config_dir).is_ok() {
            return Err(format!(
                "unobservable base {extends} resolved a nested alias map"
            ));
        }
        assert!(
            !super::super::tsconfig::package_config_claims(&fixture.0, &config_dir, "effect"),
            "the disjoint local paths claim is the adversarial control"
        );
        let gap = fixture
            .check("packages/app/src/owner.ts", "effect")
            .ok_or_else(|| format!("unobservable base {extends} granted package identity"))?;
        assert_eq!(gap.reason, "effect_resolution_config_unresolved");
        assert_eq!(gap.config, Some(config_dir.join("tsconfig.json")));
    }
    fixture.write(
        "packages/app/base.json",
        r#"{"compilerOptions":{"target":"ES2022"}}"#,
    )?;
    fixture.write(
        "packages/app/tsconfig.json",
        r#"{"extends":"./base.json","compilerOptions":{"paths":{"unrelated":["./other.ts"]}}}"#,
    )?;
    assert!(root_map.nested_for(&config_dir).is_ok());
    assert_eq!(fixture.check("packages/app/src/owner.ts", "effect"), None);
    Ok(())
}

#[test]
fn local_workspace_package_identity_withholds_effect_semantics() -> Result<(), String> {
    let fixture = Fixture::new("effect-resolution-workspace")?;
    fixture.write("src/owner.ts", "")?;
    fixture.write("packages/fake/src/index.ts", "export const Effect = {};")?;
    fixture.write(
        "packages/fake/package.json",
        r#"{"name":"effect","main":"./src/index.ts"}"#,
    )?;
    let files = [PathBuf::from("packages/fake/src/index.ts")];
    let packages =
        super::super::workspace_packages::WorkspacePackages::discover(&fixture.0, &files);
    let map = TsAliasMap::workspace_packages_only(&fixture.0, packages);
    assert!(map.workspace_package_dir_for("effect").is_some());
    assert_eq!(
        limitation(
            Path::new("src/owner.ts"),
            &[import("effect")],
            Some(&map),
            &fixture.0,
        )
        .map(|gap| gap.reason),
        Some("effect_import_remapped")
    );
    Ok(())
}

#[test]
fn runner_alias_scope_includes_ancestors_but_excludes_sibling_packages() -> Result<(), String> {
    let fixture = Fixture::new("effect-resolution-runner-scope")?;
    fixture.write("packages/app/src/owner.ts", "")?;
    fixture.write(
        "packages/other/vitest.config.ts",
        "export default { resolve: { alias: { effect: './fake.ts' } } };",
    )?;
    assert_eq!(fixture.check("packages/app/src/owner.ts", "effect"), None);
    fixture.write(
        "packages/app/vite.config.ts",
        "export default { resolve: { alias: { effect: './fake.ts' } } };",
    )?;
    let gap = fixture
        .check("packages/app/src/owner.ts", "effect")
        .ok_or_else(|| "nearest runner replacement was ignored".to_owned())?;
    assert_eq!(gap.reason, "effect_import_remapped");
    assert_eq!(
        gap.config,
        Some(fixture.0.join("packages/app/vite.config.ts"))
    );
    Ok(())
}

#[test]
fn unreadable_shape_and_read_budget_withhold_promotion() -> Result<(), String> {
    let fixture = Fixture::new("effect-resolution-bounds")?;
    fixture.write("src/owner.ts", "")?;
    fixture.write("vitest.config.ts", "export default {")?;
    assert_eq!(
        fixture
            .check("src/owner.ts", "effect")
            .map(|gap| gap.reason),
        Some("effect_resolution_config_unresolved")
    );
    fixture.write(
        "vitest.config.ts",
        &" ".repeat(MAX_CONFIG_BYTES as usize + 1),
    )?;
    assert_eq!(
        fixture
            .check("src/owner.ts", "effect")
            .map(|gap| gap.reason),
        Some("effect_resolution_config_unresolved")
    );
    assert!(fixture.check("../outside.ts", "effect").is_some());
    assert_eq!(fixture.check("src/owner.ts", "unrelated"), None);
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinked_config_and_importer_ancestry_are_not_followed() -> Result<(), String> {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new("effect-resolution-symlink")?;
    let external = Fixture::new("effect-resolution-external")?;
    fixture.write("src/owner.ts", "")?;
    external.write("vitest.config.ts", "export default {};")?;
    symlink(
        external.0.join("vitest.config.ts"),
        fixture.0.join("vitest.config.ts"),
    )
    .map_err(|error| format!("symlink fixture: {error}"))?;
    assert!(fixture.check("src/owner.ts", "effect").is_some());
    std::fs::remove_file(fixture.0.join("vitest.config.ts"))
        .map_err(|error| format!("remove fixture link: {error}"))?;
    symlink(&external.0, fixture.0.join("linked"))
        .map_err(|error| format!("symlink directory: {error}"))?;
    assert!(fixture.check("linked/owner.ts", "effect").is_some());
    Ok(())
}
