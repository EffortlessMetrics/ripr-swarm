use super::*;

#[test]
fn literal_json_admission_preserves_binding_and_operand_refusals() -> Result<(), String> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/owner_return_pin_json_real_literal/input");
    for (prelude, body, admitted) in [
        (
            "use serde_json::json;",
            "let p = json!({\"uri\":\"untitled:save\",\"text\":null}); assert_eq!(weight(4),12);",
            true,
        ),
        (
            "use serde_json::{Value, json};",
            "assert_eq!(weight(4), json!(12));",
            true,
        ),
        (
            "use serde_json::json;",
            "let p = json!(-7); assert_eq!(weight(4),12);",
            true,
        ),
        (
            "use serde_json::json;",
            "let p=json!(2147483647); assert_eq!(weight(4),12);",
            true,
        ),
        (
            "use serde_json::json;",
            "let p=json!(-2147483648); assert_eq!(weight(4),12);",
            true,
        ),
        (
            "use serde_json::json;",
            "let p=json!(2147483648); assert_eq!(weight(4),12);",
            false,
        ),
        (
            "use serde_json::json;",
            r#"let p=json!("\u0041"); assert_eq!(weight(4),12);"#,
            false,
        ),
        (
            "use serde_json::json;",
            r#"let p=json!("\/"); assert_eq!(weight(4),12);"#,
            false,
        ),
        ("", "let p = json!(null); assert_eq!(weight(4),12);", false),
        (
            "use foreign::json;",
            "let p = json!(null); assert_eq!(weight(4),12);",
            false,
        ),
        (
            "use serde_json::json; macro_rules! json { ($($t:tt)*) => { return }; }",
            "let p = json!(null); assert_eq!(weight(4),12);",
            false,
        ),
        (
            "mod serde_json {} use serde_json::json;",
            "let p = json!(null); assert_eq!(weight(4),12);",
            false,
        ),
        (
            "use other as serde_json; use serde_json::json;",
            "let p = json!(null); assert_eq!(weight(4),12);",
            false,
        ),
        (
            "mod other { use serde_json::json; }",
            "let p = json!(null); assert_eq!(weight(4),12);",
            false,
        ),
        (
            "#[cfg(any())] use serde_json::json;",
            "let p = json!(null); assert_eq!(weight(4),12);",
            false,
        ),
        (
            "use serde_json::json;",
            "assert_eq!(weight(4),json!(other()));",
            false,
        ),
        (
            "use serde_json::json;",
            "let p = json!({\"x\": nested!()}); assert_eq!(weight(4),12);",
            false,
        ),
        (
            "use serde_json::json;",
            "assert_eq!(weight(4),json!(({return; 12})));",
            false,
        ),
        (
            "use serde_json::json;",
            "let _unused = || { let p=json!(null); assert_eq!(weight(4),12); };",
            false,
        ),
        (
            "use serde_json::json;",
            "let p=json!(1 . 0); assert_eq!(weight(4),12);",
            false,
        ),
    ] {
        let tests = format!("{prelude}\nuse demo::weight;\n#[test]\nfn checks() {{ {body} }}\n");
        let refusal = weight_refusal_under(&tests, &[], Some(&fixture));
        assert_eq!(refusal.is_none(), admitted, "{tests}: {refusal:?}");
    }
    Ok(())
}

#[test]
fn literal_json_namespace_in_another_source_file_stays_uncredited() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/owner_return_pin_json_real_literal/input");
    let tests = "use serde_json::json; use demo::weight; #[test] fn checks() { let p=json!(null); assert_eq!(weight(4),12); }";
    for parent in [
        "extern crate foreign as serde_json;",
        "use foreign as serde_json;",
        "use foreign::serde_json;",
        "mod serde_json {}",
    ] {
        assert!(
            weight_refusal_under(tests, &[("src/namespace.rs", parent)], Some(&fixture)).is_some(),
            "{parent}"
        );
    }
}

#[test]
fn literal_json_configuration_and_lock_changes_revoke_the_next_analysis() -> Result<(), String> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/owner_return_pin_json_real_literal/input");
    let manifest =
        std::fs::read_to_string(fixture.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let lock = std::fs::read_to_string(fixture.join("Cargo.lock")).map_err(|e| e.to_string())?;
    let root = crate::analysis::facts::drop_in::temp_workspace(
        "json-identity",
        &[
            ("Cargo.toml", &manifest),
            ("Cargo.lock", &lock),
            ("src/lib.rs", "pub fn weight(x:u32)->u32{x*3}"),
            ("tests/save.rs", "#[test] fn checks() {}"),
        ],
    )?;
    let result = (|| -> Result<(), String> {
        // One authority serves one analysis and keeps its per-file verdict
        // (#16038); each edit below is observed by the next analysis.
        let authority = || crate::analysis::facts::drop_in::DropInManifests::new(&root);
        let file = Path::new("tests/save.rs");
        let first = authority();
        assert!(
            first.verified_literal_json(file),
            "canonical dependency resolves"
        );
        for config_path in [".cargo/config.toml", "tests/.cargo/config.toml"] {
            let path = root.join(config_path);
            std::fs::create_dir_all(path.parent().ok_or("config parent")?)
                .map_err(|e| e.to_string())?;
            std::fs::write(&path, "[source.crates-io]\nreplace-with='fake'\n")
                .map_err(|e| e.to_string())?;
            assert!(!authority().verified_literal_json(file), "{config_path}");
            assert!(
                first.verified_literal_json(file),
                "an analysis keeps the verdict it started with"
            );
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
            assert!(authority().verified_literal_json(file));
        }
        let changed_lock = lock.replace(
            "c841b55ecdae098c80dcae9cf767f6f8a0c2cdb3416bbef72181df4d0fe73f14",
            "0000000000000000000000000000000000000000000000000000000000000000",
        );
        assert_ne!(changed_lock, lock);
        std::fs::write(root.join("Cargo.lock"), changed_lock).map_err(|e| e.to_string())?;
        assert!(!authority().verified_literal_json(file));
        std::fs::write(root.join("Cargo.lock"), &lock).map_err(|e| e.to_string())?;
        assert!(authority().verified_literal_json(file));
        for dependency in [
            "serde_json={version='=1.0.151',optional=true}",
            "serde_json={version='=1.0.151',package='foreign'}",
            "serde_json={path='fake'}",
        ] {
            let changed = manifest.replace("serde_json=\"=1.0.151\"", dependency);
            assert_ne!(changed, manifest);
            std::fs::write(root.join("Cargo.toml"), changed).map_err(|e| e.to_string())?;
            assert!(!authority().verified_literal_json(file), "{dependency}");
        }
        std::fs::write(root.join("Cargo.toml"), &manifest).map_err(|e| e.to_string())?;
        std::fs::remove_file(root.join("Cargo.lock")).map_err(|e| e.to_string())?;
        assert!(
            !authority().verified_literal_json(file),
            "unlocked dependency"
        );
        Ok(())
    })();
    std::fs::remove_dir_all(root).map_err(|e| e.to_string())?;
    result
}

#[test]
fn literal_json_identity_accepts_each_audited_release_with_its_own_checksum() -> Result<(), String>
{
    const OLD: &str = "c841b55ecdae098c80dcae9cf767f6f8a0c2cdb3416bbef72181df4d0fe73f14";
    // The identity check runs `cargo metadata --offline`, which needs the
    // locked release in the local registry cache. A fresh CI runner caches
    // only what this repository's own Cargo.lock pins, so only that release
    // (1.0.157 since #17420) can be proved end to end here; an older audited
    // release such as 1.0.154 fails offline resolution on hosted runners.
    literal_json_release_is_bound_to_its_checksum(
        "1.0.157",
        "debc07d7854b58dfc9e9b75c1ed833dbc8fa7e5a1458fc0c7e33d217567eb9cc",
        OLD,
    )
}

fn literal_json_release_is_bound_to_its_checksum(
    release: &str,
    checksum: &str,
    fixture_checksum: &str,
) -> Result<(), String> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/owner_return_pin_json_real_literal/input");
    let manifest = std::fs::read_to_string(fixture.join("Cargo.toml"))
        .map_err(|e| e.to_string())?
        .replace("=1.0.151", &format!("={release}"));
    let lock = std::fs::read_to_string(fixture.join("Cargo.lock")).map_err(|e| e.to_string())?;
    let release_lock = lock.replace("version = \"1.0.151\"", &format!("version = \"{release}\""));
    assert_ne!(release_lock, lock, "fixture locks serde_json 1.0.151");
    let root = crate::analysis::facts::drop_in::temp_workspace(
        &format!("json-release-{release}"),
        &[
            ("Cargo.toml", &manifest),
            (
                "Cargo.lock",
                &release_lock.replace(fixture_checksum, checksum),
            ),
            ("src/lib.rs", "pub fn weight(x:u32)->u32{x*3}"),
            ("tests/save.rs", "#[test] fn checks() {}"),
        ],
    )?;
    let result = (|| -> Result<(), String> {
        let file = Path::new("tests/save.rs");
        let verified = || {
            crate::analysis::facts::drop_in::DropInManifests::new(&root).verified_literal_json(file)
        };
        assert!(verified(), "{release} with its crates.io checksum");
        // Each release is bound to its own checksum, not to any audited one.
        std::fs::write(root.join("Cargo.lock"), &release_lock).map_err(|e| e.to_string())?;
        assert!(!verified(), "{release} carrying the 1.0.151 checksum");
        std::fs::write(
            root.join("Cargo.lock"),
            release_lock
                .replace(fixture_checksum, checksum)
                .replace(&format!("version = \"{release}\""), "version = \"1.0.153\""),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            manifest.replace(&format!("={release}"), "=1.0.153"),
        )
        .map_err(|e| e.to_string())?;
        assert!(!verified(), "an unaudited release");
        Ok(())
    })();
    std::fs::remove_dir_all(root).map_err(|e| e.to_string())?;
    result
}

/// #14116: a virtual workspace root declares nothing; the member that uses
/// `json!` declares serde_json itself. The importing file's own resolved edge
/// stays the authority, so a sibling member without the dependency is refused.
#[test]
fn literal_json_identity_follows_a_member_declaration_under_a_virtual_root() -> Result<(), String> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/owner_return_pin_json_real_literal/input");
    let package = std::fs::read_to_string(fixture.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let manifest = package.replace("\n[workspace]\n", "\n");
    assert_ne!(manifest, package, "the member is not a workspace root");
    let before_other = "[[package]]\nname = \"proc-macro2\"";
    let lock = std::fs::read_to_string(fixture.join("Cargo.lock")).map_err(|e| e.to_string())?;
    let member_lock = lock.replace(
        before_other,
        &format!("[[package]]\nname = \"other\"\nversion = \"0.1.0\"\n\n{before_other}"),
    );
    assert_ne!(
        member_lock, lock,
        "fixture lock orders proc-macro2 after other"
    );
    const VIRTUAL: &str = "[workspace]\nmembers=['crates/demo','crates/other']\nresolver='3'\n";
    const OTHER: &str = "[package]\nname=\"other\"\nversion=\"0.1.0\"\nedition=\"2024\"\n";
    let root = crate::analysis::facts::drop_in::temp_workspace(
        "json-member",
        &[
            ("Cargo.toml", VIRTUAL),
            ("Cargo.lock", &member_lock),
            ("crates/demo/Cargo.toml", &manifest),
            ("crates/demo/src/lib.rs", "pub fn weight(x:u32)->u32{x*3}"),
            ("crates/demo/tests/save.rs", "#[test] fn checks() {}"),
            ("crates/other/Cargo.toml", OTHER),
            ("crates/other/src/lib.rs", ""),
            ("crates/other/tests/save.rs", "#[test] fn checks() {}"),
        ],
    )?;
    let result = (|| -> Result<(), String> {
        let verified = |file: &str| {
            crate::analysis::facts::drop_in::DropInManifests::new(&root)
                .verified_literal_json(Path::new(file))
        };
        let write = |path: &str, text: &str| {
            std::fs::write(root.join(path), text).map_err(|e| e.to_string())
        };
        assert!(
            verified("crates/demo/tests/save.rs"),
            "the declaring member's own edge resolves"
        );
        assert!(
            !verified("crates/other/tests/save.rs"),
            "a member without the dependency has no edge"
        );
        // The same answer reaches the assertion: the literal `json!` leaves the
        // equality credited in the declaring member and refused in the other.
        let refusal = |member: &str| -> Result<Option<AssertionRefusal>, String> {
            let tests = "use serde_json::json;\nuse demo::weight;\n#[test]\nfn checks() { let p = json!({\"uri\":\"untitled:save\",\"text\":null}); assert_eq!(weight(4),12); }\n";
            let lib = format!("{member}/src/lib.rs");
            let file = format!("{member}/tests/save.rs");
            let mut index = index(&[(lib.as_str(), WEIGHT_LIB), (file.as_str(), tests)]);
            index.drop_in_manifests = crate::analysis::facts::drop_in::DropInManifests::new(&root);
            let test = index
                .tests()
                .iter()
                .find(|test| test.file == Path::new(&file))
                .ok_or("the member test must be indexed")?;
            let assertion = test.assertions.first().ok_or("the assertion must parse")?;
            Ok(OwnerPinSyntax::default().refusal(test, assertion, &index))
        };
        let credited = refusal("crates/demo")?;
        assert!(credited.is_none(), "declaring member: {credited:?}");
        assert!(
            refusal("crates/other")?.is_some(),
            "member without the edge"
        );
        // The root must name the declaring member for the prefilter to pass.
        write("Cargo.toml", &VIRTUAL.replace("'crates/demo',", ""))?;
        assert!(!verified("crates/demo/tests/save.rs"), "unnamed member");
        write("Cargo.toml", VIRTUAL)?;
        assert!(verified("crates/demo/tests/save.rs"));
        // Every refusal of the single-package profile still holds for a member.
        for dependency in [
            "serde_json={version='=1.0.151',optional=true}",
            "serde_json={version='=1.0.151',package='foreign'}",
            "serde_json={path='fake'}",
        ] {
            let changed = manifest.replace("serde_json=\"=1.0.151\"", dependency);
            assert_ne!(changed, manifest);
            write("crates/demo/Cargo.toml", &changed)?;
            assert!(!verified("crates/demo/tests/save.rs"), "{dependency}");
        }
        write("crates/demo/Cargo.toml", &manifest)?;
        assert!(verified("crates/demo/tests/save.rs"));
        write(
            "Cargo.lock",
            &member_lock.replace(
                "c841b55ecdae098c80dcae9cf767f6f8a0c2cdb3416bbef72181df4d0fe73f14",
                "0000000000000000000000000000000000000000000000000000000000000000",
            ),
        )?;
        assert!(!verified("crates/demo/tests/save.rs"), "changed checksum");
        Ok(())
    })();
    std::fs::remove_dir_all(root).map_err(|e| e.to_string())?;
    result
}

#[test]
fn literal_json_binding_in_a_withheld_file_remains_a_refusal() -> Result<(), String> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/owner_return_pin_json_real_literal/input");
    let tests = "use serde_json::json; use demo::weight; #[test] fn checks() { let p=json!(null); assert_eq!(weight(4),12); }";
    let mut index = index(&[(LIB, WEIGHT_LIB), (TESTS, tests)]);
    index.drop_in_manifests = crate::analysis::facts::drop_in::DropInManifests::new(&fixture);
    let test = index
        .tests()
        .iter()
        .find(|t| t.file == Path::new(TESTS))
        .ok_or("one indexed test")?;
    assert_eq!(test.assertions.len(), 1);
    for source in [
        "extern crate foreign as serde_json;",
        "macro_rules! json { ($($t:tt)*) => { return }; }",
    ] {
        let mut withheld = WithheldMacroBindings::default();
        withheld.absorb(
            Path::new("hidden.rs"),
            source,
            index.macro_scope_crates(),
            &index.drop_in_manifests,
        );
        assert!(
            OwnerPinSyntax::default()
                .with_withheld(withheld)
                .refusal(test, &test.assertions[0], &index)
                .is_some(),
            "{source}"
        );
    }
    Ok(())
}

/// #8797: a file that is both a test file and a module parent is read twice,
/// with the assertion-context macro list (which trusts `json!`) for its own
/// tests and the plain trusted list for the module declarations it holds.
/// One shared memo entry made a test's verdict depend on whether a probe in
/// a child module reached the file first, which with parallel workers is
/// scheduling. The verdict of each test must not depend on the order.
#[test]
fn a_test_file_that_is_also_a_module_parent_is_read_the_same_in_either_order() -> Result<(), String>
{
    const PARENT: &str = "tests/json_parent.rs";
    const NESTED: &str = "tests/json_parent/child.rs";
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/owner_return_pin_json_real_literal/input");
    let parent_src = "use serde_json::{Value, json};\nuse demo::weight;\n#[test]\nfn parent_checks() { assert_eq!(weight(4), json!(12)); }\nmod child;\n";
    let child_src =
        "use demo::weight;\n#[test]\nfn child_checks() { assert_eq!(weight(4), 12); }\n";
    let build = || {
        let mut index = index_with_provenance(
            &[(LIB, WEIGHT_LIB), (PARENT, parent_src), (NESTED, child_src)],
            &[(
                NESTED,
                SourceRoleProvenance {
                    edges: vec![module_edge(PARENT, NESTED, "child", 5, false)],
                    earliest_unresolved_reason: None,
                    ..Default::default()
                },
            )],
        );
        index.drop_in_manifests = crate::analysis::facts::drop_in::DropInManifests::new(&fixture);
        index
    };
    let refusal_of = |syntax: &OwnerPinSyntax,
                      index: &RustIndex,
                      file: &str|
     -> Result<Option<AssertionRefusal>, String> {
        let test = index
            .tests()
            .iter()
            .find(|test| test.file == Path::new(file))
            .ok_or_else(|| format!("{file}: the fixture test must be indexed"))?;
        let assertion = test
            .assertions
            .first()
            .ok_or_else(|| format!("{file}: the test's assertion must parse"))?;
        Ok(syntax.refusal(test, assertion, index))
    };

    let index = build();
    let alone = refusal_of(&OwnerPinSyntax::default(), &index, PARENT)?;
    assert!(
        alone.is_none(),
        "the json! assertion is admitted on a fresh run: {alone:?}"
    );
    let child_alone = refusal_of(&OwnerPinSyntax::default(), &index, NESTED)?;

    // The nested test first: it reads the parent file for the `mod child;`
    // declaration before the parent's own test is judged.
    let syntax = OwnerPinSyntax::default();
    let child_first = refusal_of(&syntax, &index, NESTED)?;
    let parent_after_child = refusal_of(&syntax, &index, PARENT)?;
    assert_eq!(child_first, child_alone);
    assert_eq!(
        parent_after_child, alone,
        "the parent's verdict must not depend on the nested test running first"
    );

    // The parent first, then the nested test: the nested test's own verdict
    // must not depend on the parent's entry either.
    let syntax = OwnerPinSyntax::default();
    let parent_first = refusal_of(&syntax, &index, PARENT)?;
    let child_after_parent = refusal_of(&syntax, &index, NESTED)?;
    assert_eq!(parent_first, alone);
    assert_eq!(
        child_after_parent, child_alone,
        "the nested test's verdict must not depend on the parent running first"
    );
    Ok(())
}
