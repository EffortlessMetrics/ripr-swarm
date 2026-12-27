#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::*;

#[test]
fn old_fn_and_fn_untraced_libraries_do_not_supply_qualified_profiles() {
    // Effect.fn and fnUntraced were introduced during 3.x. A major alone is
    // insufficient; this adapter qualifies one library floor per major rather
    // than inferring a different historical feature set for each constructor.
    for declaration in [
        "3.0.0", "3.10.0", "3.11.0", "3.12.0", "3.22.3", "^3.22.3", "~3.22.3", "4.0.0", "4.1.0",
        "4.2.0", "^4.2.0", "~4.2.0",
    ] {
        assert_eq!(stable_major(declaration), None, "{declaration}");
    }
}

#[test]
fn exact_floors_and_current_pins_supply_their_qualified_major() {
    for declaration in ["3.22.4", "^3.22.4", "~3.22.4", "3.22.6"] {
        assert_eq!(
            stable_major(declaration),
            Some(EffectVersion::V3),
            "{declaration}"
        );
    }
    for declaration in ["4.2.1", "^4.2.1", "~4.2.1", "4.2.2"] {
        assert_eq!(
            stable_major(declaration),
            Some(EffectVersion::V4),
            "{declaration}"
        );
    }
    for declaration in [
        "2.99.0",
        "5.0.0",
        "4.2.1-beta.1",
        "^3.22.4 || ^4.2.1",
        "catalog:",
    ] {
        assert_eq!(stable_major(declaration), None, "{declaration}");
    }
}

#[test]
fn ordinary_runner_profile_needs_neither_adapter_nor_vitest_declaration() -> Result<(), String> {
    let root = super::super::tests::ts_unique_tempdir("effect-library-floor")?;
    let result = (|| {
        for (declaration, expected) in [
            ("3.0.0", EffectVersion::Unresolved),
            ("3.11.0", EffectVersion::Unresolved),
            ("3.22.4", EffectVersion::V3),
            ("3.22.6", EffectVersion::V3),
            ("4.2.0", EffectVersion::Unresolved),
            ("4.2.1", EffectVersion::V4),
        ] {
            super::super::tests::ts_write_file(
                &root.join("package.json"),
                &serde_json::json!({ "dependencies": { "effect": declaration } }).to_string(),
            )?;
            let profile = resolve(Path::new("src/owner.ts"), &root);
            assert_eq!(profile.version, expected, "{declaration}");
            assert!(!profile.adapter_compatible, "no adapter was declared");
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(root);
    result
}

#[test]
fn an_old_secondary_declaration_cannot_be_hidden_by_a_current_dependency() -> Result<(), String> {
    let root = super::super::tests::ts_unique_tempdir("effect-library-floor-conflict")?;
    let result = (|| {
        super::super::tests::ts_write_file(
            &root.join("package.json"),
            r#"{"dependencies":{"effect":"3.22.6"},"peerDependencies":{"effect":"^3.0.0"}}"#,
        )?;
        assert_eq!(
            resolve(Path::new("owner.ts"), &root).version,
            EffectVersion::Unresolved
        );
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(root);
    result
}
