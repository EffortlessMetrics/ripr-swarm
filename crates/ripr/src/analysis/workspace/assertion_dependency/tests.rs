#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::workspace"))]
use super::*;

#[test]
fn json_member_snapshots_revoke_changed_or_missing_manifests()
-> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-json-member-receipt-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("member"))?;
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let root = root.canonicalize()?;
        let member = root.join("member/Cargo.toml");
        std::fs::write(&member, "[dependencies]\nserde_json='=1.0.151'\n")?;
        let metadata = serde_json::json!({"packages":[{"manifest_path":member}]});
        let before = json_manifest_digests(&metadata, &root).ok_or("missing snapshot")?;
        assert_eq!(
            before,
            json_manifest_digests(&metadata, &root).ok_or("unstable snapshot")?
        );
        std::fs::write(&member, "[dependencies]\nserde_json={path='../fake'}\n")?;
        assert_ne!(
            before,
            json_manifest_digests(&metadata, &root).ok_or("missing changed snapshot")?
        );
        std::fs::remove_file(&member)?;
        assert!(json_manifest_digests(&metadata, &root).is_none());
        assert!(json_manifest_digests(&serde_json::json!({"packages":[{}]}), &root).is_none());
        Ok(())
    })();
    std::fs::remove_dir_all(&root)?;
    result
}

#[test]
fn windows_environment_names_preserve_registry_and_home_authority() {
    for key in [
        "cargo_source_crates_io_replace_with",
        "Cargo_Registries_Fake_Index",
    ] {
        assert!(relevant_environment_name_with_case(
            std::ffi::OsStr::new(key),
            true
        ));
        assert!(!environment_allowed(&BTreeMap::from([(
            environment_key(key.into(), true),
            "fake".into()
        )])));
    }
    for key in ["cargo_home", "Path", "UserProfile"] {
        assert!(relevant_environment_name_with_case(
            std::ffi::OsStr::new(key),
            true
        ));
        assert_eq!(environment_key(key.into(), true), key.to_ascii_uppercase());
    }
    assert!(!relevant_environment_name_with_case(
        std::ffi::OsStr::new("cargo_home"),
        false
    ));
}

#[test]
fn exact_regular_manifest_and_refusals() -> Result<(), String> {
    let source = "[package]\nname='subject'\nversion='0.1.0'\n[dependencies]\nanyhow='=1.0.100'\n";
    let value: toml::Value = toml::from_str(source).map_err(|e| e.to_string())?;
    assert!(manifest_eligible(&value));
    for change in [
        "anyhow={version='=1.0.100',optional=true}",
        "anyhow={version='=1.0.100',path='local'}",
        "anyhow={version='=1.0.100',package='other'}",
        "anyhow={workspace=true}",
        "anyhow='1'",
    ] {
        let changed: toml::Value = toml::from_str(&source.replace("anyhow='=1.0.100'", change))
            .map_err(|e| e.to_string())?;
        assert!(!manifest_eligible(&changed), "{change}");
    }
    for suffix in [
        "[lib]\nharness=false",
        "[lib]\ntest=false",
        "[patch.crates-io]\nanyhow={path='local'}",
        "[replace]\n'anyhow:1.0.100'={path='local'}",
        "[target.'cfg(unix)'.dependencies]\nfoo='1'",
    ] {
        let changed: toml::Value =
            toml::from_str(&format!("{source}{suffix}\n")).map_err(|e| e.to_string())?;
        assert!(!manifest_eligible(&changed), "{suffix}");
    }
    Ok(())
}

#[test]
fn injected_config_and_environment_refusals() -> Result<(), String> {
    for source in [
        "[source.crates-io]\nreplace-with='fake'",
        "paths=['fake']",
        "[patch.crates-io]\nanyhow={path='fake'}",
        "[replace]\n'anyhow:1.0.100'={path='fake'}",
        "[env]\nCARGO_HOME='fake'",
        "[env]\nCARGO_REGISTRIES_TEST_INDEX={value='fake'}",
    ] {
        let value: toml::Value = toml::from_str(source).map_err(|e| e.to_string())?;
        assert!(!config_allowed(&value), "{source}");
    }
    let ordinary: toml::Value =
        toml::from_str("[build]\njobs=2\n[env]\nTMPDIR='target'").map_err(|e| e.to_string())?;
    assert!(config_allowed(&ordinary));
    for key in [
        "CARGO_SOURCE_CRATES_IO_REPLACE_WITH",
        "CARGO_REGISTRIES_FAKE_INDEX",
        "CARGO_REGISTRY_DEFAULT",
    ] {
        assert!(!environment_allowed(&BTreeMap::from([(
            key.into(),
            "fake".into()
        )])));
    }
    assert!(environment_allowed(&BTreeMap::from([
        ("CARGO_HOME".into(), "cache".into()),
        ("CARGO_BUILD_JOBS".into(), "2".into()),
        ("CARGO_TARGET_DIR".into(), "target".into())
    ])));
    Ok(())
}

#[derive(Clone)]
struct HomeEnvironment {
    cargo_home: Option<std::ffi::OsString>,
    home: Option<PathBuf>,
}

impl home::env::Env for HomeEnvironment {
    fn home_dir(&self) -> Option<PathBuf> {
        self.home.clone()
    }

    fn current_dir(&self) -> std::io::Result<PathBuf> {
        Err(std::io::Error::other("snapshot must use the metadata cwd"))
    }

    fn var_os(&self, key: &str) -> Option<std::ffi::OsString> {
        (key == "CARGO_HOME")
            .then(|| self.cargo_home.clone())
            .flatten()
    }
}

#[test]
fn assertion_snapshot_uses_cargo_home_fallback_without_home_environment() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-assertion-home-fallback-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let fallback = root.join("owned-home");
    let cargo_home = fallback.join(".cargo");
    std::fs::create_dir_all(&cargo_home).map_err(|e| e.to_string())?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let config = cargo_home.join("config.toml");
    for cargo_home_value in [None, Some(std::ffi::OsString::new())] {
        let home_env = HomeEnvironment {
            cargo_home: cargo_home_value.clone(),
            home: Some(fallback.clone()),
        };
        let env = if cargo_home_value.is_some() {
            BTreeMap::from([("CARGO_HOME".into(), String::new())])
        } else {
            BTreeMap::new()
        };
        let read = || snapshot_with_environment(&root, &env, &home_env);
        let absent = read().ok_or("OS Cargo-home fallback must be discoverable")?;
        assert_eq!(
            absent.get("effective-home"),
            cargo_home.to_str().map(String::from).as_ref()
        );
        std::fs::write(&config, "[build]\njobs=1\n").map_err(|e| e.to_string())?;
        let configured = read().ok_or("ordinary fallback configuration must qualify")?;
        assert_ne!(configured, absent, "fallback config bytes participate");
        std::fs::write(&config, "[build]\njobs=2\n").map_err(|e| e.to_string())?;
        assert_ne!(
            read(),
            Some(configured.clone()),
            "fallback config edits invalidate"
        );
        std::fs::write(&config, "[source.crates-io]\nreplace-with='fake'\n")
            .map_err(|e| e.to_string())?;
        assert!(read().is_none(), "fallback source replacement must refuse");
        std::fs::write(&config, "[build\n").map_err(|e| e.to_string())?;
        assert!(read().is_none(), "malformed fallback config must refuse");
        std::fs::remove_file(&config).map_err(|e| e.to_string())?;
        assert_eq!(read(), Some(absent), "removing config restores identity");
        let source_override =
            BTreeMap::from([("CARGO_SOURCE_CRATES_IO_REPLACE_WITH".into(), "fake".into())]);
        assert!(snapshot_with_environment(&root, &source_override, &home_env).is_none());
    }
    let undiscoverable = HomeEnvironment {
        cargo_home: None,
        home: None,
    };
    assert!(snapshot_with_environment(&root, &BTreeMap::new(), &undiscoverable).is_none());
    std::fs::remove_dir_all(root).map_err(|e| e.to_string())
}

#[test]
fn assertion_snapshot_resolves_relative_home_at_metadata_root() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-assertion-home-relative-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("explicit-home")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.join("fallback-home/.cargo")).map_err(|e| e.to_string())?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    for (cargo_home, home, expected) in [
        (Some("explicit-home"), None, root.join("explicit-home")),
        (
            None,
            Some("fallback-home"),
            root.join("fallback-home/.cargo"),
        ),
    ] {
        let home_env = HomeEnvironment {
            cargo_home: cargo_home.map(std::ffi::OsString::from),
            home: home.map(PathBuf::from),
        };
        let env = cargo_home
            .map(|value| BTreeMap::from([("CARGO_HOME".into(), value.into())]))
            .unwrap_or_default();
        let before = snapshot_with_environment(&root, &env, &home_env)
            .ok_or("relative Cargo-home snapshot")?;
        assert_eq!(
            before.get("effective-home"),
            expected.to_str().map(String::from).as_ref()
        );
        std::fs::write(expected.join("config.toml"), "[build]\njobs=1\n")
            .map_err(|e| e.to_string())?;
        let configured = snapshot_with_environment(&root, &env, &home_env)
            .ok_or("relative Cargo-home configuration")?;
        assert_ne!(before, configured, "relative config binds at metadata root");
    }
    std::fs::remove_dir_all(root).map_err(|e| e.to_string())
}

#[test]
fn flag_identity_changes_are_bound_without_flag_interpretation() {
    let empty = BTreeMap::new();
    for key in ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"] {
        let first = BTreeMap::from([(key.into(), "--cfg harmless_a".into())]);
        let second = BTreeMap::from([(key.into(), "--cfg harmless_b".into())]);
        let identity = environment_identity_inputs(&first);
        assert!(identity.contains_key(&format!("env:{key}")));
        assert_ne!(identity, environment_identity_inputs(&empty));
        assert_ne!(identity, environment_identity_inputs(&second));
        // Hash binding is not an approval or interpretation of the flags.
        assert!(environment_allowed(&first));
    }
}

#[test]
fn canonical_lock_requires_unique_checksum_identity() {
    let source = format!(
        "version=4\n[[package]]\nname='anyhow'\nversion='1.0.100'\nsource='{SOURCE}'\nchecksum='{CHECKSUM}'\n"
    );
    assert!(valid_lock(source.as_bytes()));
    assert!(!valid_lock(source.replace(CHECKSUM, "wrong").as_bytes()));
    assert!(!valid_lock(
        source
            .replace(SOURCE, "registry+https://fake.invalid/index")
            .as_bytes()
    ));
    assert!(!valid_lock(source.replace("1.0.100", "1.0.99").as_bytes()));
    assert!(!valid_lock(
        format!("{source}{}", source.replace("version=4\n", "")).as_bytes()
    ));
}

#[test]
fn resolved_regular_edge_and_library_controls() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-anyhow-identity-test-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root)?;
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        std::fs::write(root.join("Cargo.toml"), "")?;
        std::fs::write(root.join("lib.rs"), "")?;
        let root = root.canonicalize()?;
        let id = "registry+https://github.com/rust-lang/crates.io-index#anyhow@1.0.100";
        let metadata = serde_json::json!({
            "packages": [
                {"id":"owner", "manifest_path":root.join("Cargo.toml"), "dependencies":[{"name":"anyhow", "source":SOURCE, "optional":false,"kind":null,"rename":null,"target":null}],
                "targets":[{"kind":["lib"],"test":true,"src_path":root.join("lib.rs")}]},
                {"id":id,"name":"anyhow","version":"1.0.100","source":SOURCE}
            ],
            "resolve":{"nodes":[{"id":"owner","deps":[{"name":"anyhow","pkg":id,"dep_kinds":[{"kind":null,"target":null}]}]}]}
        });
        assert!(resolved_library(&metadata, &root).is_some());
        for (pointer, replacement) in [
            (
                "/packages/0/dependencies/0/optional",
                serde_json::json!(true),
            ),
            (
                "/packages/0/dependencies/0/rename",
                serde_json::json!("other"),
            ),
            ("/packages/0/dependencies/0/kind", serde_json::json!("dev")),
            (
                "/packages/0/dependencies/0/target",
                serde_json::json!("cfg(unix)"),
            ),
            ("/packages/0/targets/0/test", serde_json::json!(false)),
            ("/packages/1/source", serde_json::json!("path+file:///fake")),
            ("/resolve/nodes/0/deps/0/pkg", serde_json::json!("other")),
            (
                "/resolve/nodes/0/deps/0/dep_kinds/0/kind",
                serde_json::json!("dev"),
            ),
        ] {
            let mut changed = metadata.clone();
            let value = changed
                .pointer_mut(pointer)
                .ok_or("missing injected pointer")?;
            *value = replacement;
            assert!(resolved_library(&changed, &root).is_none(), "{pointer}");
        }
        Ok(())
    })();
    std::fs::remove_dir_all(root)?;
    result
}
