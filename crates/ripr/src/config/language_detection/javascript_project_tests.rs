#![cfg(not(ripr_lib_test_skip = "config"))]
//! #17787: a JavaScript-only tree reads as JavaScript in doctor and
//! first-pr, and `init` enables it even without a `package.json`.

use super::*;

fn scratch(name: &str, files: &[&str]) -> Result<std::path::PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-17787-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    ));
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    for file in files {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?)
            .map_err(|err| format!("create dir: {err}"))?;
        let text = if file.ends_with(".json") || file.ends_with(".toml") {
            "{}\n"
        } else {
            "export const x = 1;\n"
        };
        std::fs::write(&path, text).map_err(|err| format!("write: {err}"))?;
    }
    Ok(root)
}

#[test]
fn a_package_json_beside_javascript_only_reads_as_javascript() -> Result<(), String> {
    let cases: [(&str, &[&str], &[LanguageId]); 5] = [
        (
            "pkg-js",
            &["package.json", "src/price.js", "test/price.test.js"],
            &[LanguageId::JavaScript],
        ),
        (
            "pkg-mjs-root",
            &["package.json", "index.mjs"],
            &[LanguageId::JavaScript],
        ),
        (
            "pkg-ts",
            &["package.json", "src/price.ts", "src/helper.js"],
            &[LanguageId::TypeScript],
        ),
        (
            "tsconfig-js",
            &["package.json", "tsconfig.json", "src/price.js"],
            &[LanguageId::TypeScript],
        ),
        // A manifest with no source found keeps its earlier reading.
        ("pkg-only", &["package.json"], &[LanguageId::TypeScript]),
    ];
    for (name, files, expected) in cases {
        let root = scratch(name, files)?;
        let detected = detect_languages(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(detected, expected, "{name}");
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn doctor_scope_names_javascript_once_when_typescript_enables_it() -> Result<(), String> {
    let config = crate::config::parse_config_diagnostic(
        "[languages]\nenabled = [\"rust\", \"typescript\"]\n",
    )
    .map_err(|err| format!("config: {err:?}"))?;
    let scope = crate::output::doctor::rust_toolchain_scope(
        &Ok(config.clone()),
        &[LanguageId::JavaScript],
        false,
    );
    let crate::output::doctor::RustToolchainScope::NotInScope(reason) = scope else {
        return Err(format!("expected Rust out of scope: {scope:?}"));
    };
    assert!(reason.ends_with("in scope: javascript"), "{reason}");
    // A TypeScript project keeps naming TypeScript.
    let scope =
        crate::output::doctor::rust_toolchain_scope(&Ok(config), &[LanguageId::TypeScript], false);
    let crate::output::doctor::RustToolchainScope::NotInScope(reason) = scope else {
        return Err(format!("expected Rust out of scope: {scope:?}"));
    };
    assert!(reason.ends_with("in scope: typescript"), "{reason}");
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn first_pr_names_a_javascript_project() -> Result<(), String> {
    let root = scratch("first-pr-js", &["package.json", "src/price.js"])?;
    let (id, label, message) = crate::output::first_pr::preflight_project_check_text(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(id, "typescript_project");
    assert_eq!(label, "JavaScript project");
    assert!(
        message.starts_with("JavaScript project markers"),
        "{message}"
    );

    let root = scratch("first-pr-ts", &["package.json", "src/price.ts"])?;
    let (_, label, _) = crate::output::first_pr::preflight_project_check_text(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(label, "TypeScript project");
    Ok(())
}

#[cfg(feature = "lang-typescript")]
fn init_enabled(root: &std::path::Path) -> Result<Vec<LanguageId>, String> {
    let body = crate::config::generated_init_config_for_root(root);
    let parsed = crate::config::parse_config_diagnostic(&body)
        .map_err(|err| format!("generated config must parse: {err:?}"))?;
    Ok(parsed.languages().enabled().to_vec())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn init_enables_manifestless_javascript_source() -> Result<(), String> {
    for (name, files) in [
        ("node-test", &["src/price.js", "test/price.test.js"][..]),
        ("root-file", &["index.cjs"][..]),
        ("lib-dir", &["lib/price.mjs"][..]),
        // Below the child-directory rules, read by the source census (#20301).
        ("two-deep", &["web/app/x.js"][..]),
    ] {
        let root = scratch(name, files)?;
        let enabled = init_enabled(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert!(enabled?.contains(&LanguageId::TypeScript), "{name}");
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn init_keeps_typescript_off_for_stray_or_tooling_javascript() -> Result<(), String> {
    let cases: [(&str, &[&str]); 5] = [
        ("beside-cargo", &["Cargo.toml", "scripts/release.js"]),
        ("beside-python", &["pyproject.toml", "static/app.js"]),
        ("tooling-config", &["eslint.config.js"]),
        ("docs-site", &["docs/site.js"]),
        ("node-modules", &["node_modules/dep/index.js"]),
    ];
    for (name, files) in cases {
        let root = scratch(name, files)?;
        let enabled = init_enabled(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert!(!enabled?.contains(&LanguageId::TypeScript), "{name}");
    }
    Ok(())
}
