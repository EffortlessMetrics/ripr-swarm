#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "lsp"))]
use super::*;
use crate::config::LspDiagnosticProfile;
use serde_json::json;

fn identity(
    root: &str,
    languages: impl IntoIterator<Item = LanguageId>,
) -> LspAnalysisInputIdentity {
    LspAnalysisInputIdentity::new(
        PathBuf::from(root),
        7,
        InputIdentityComponents {
            repository_config_identity: Some("config:abc".to_string()),
            session_options_identity: Some("session:xyz".to_string()),
            requested_base: Some("origin/main".to_string()),
            resolved_base: Some("abc123".to_string()),
        },
        Mode::Draft,
        "default",
        languages,
        Some("manifest:abc".to_string()),
        Some("lockfile:def".to_string()),
        "ripr:0.10.0",
        "lsp-input-v1",
    )
}

fn committed_git_root(name: &str) -> Result<crate::lsp::tests::TempLspRoot, String> {
    let root = crate::lsp::tests::unique_lsp_test_root(name)?;
    crate::lsp::tests::run_lsp_scope_git(root.path(), &["init"])?;
    crate::lsp::tests::run_lsp_scope_git(
        root.path(),
        &["config", "user.email", "ripr@example.invalid"],
    )?;
    crate::lsp::tests::run_lsp_scope_git(root.path(), &["config", "user.name", "RIPR Test"])?;
    std::fs::write(
        root.path().join("lib.rs"),
        "pub fn gate() -> bool {\n    true\n}\n",
    )
    .map_err(|error| format!("write fixture: {error}"))?;
    crate::lsp::tests::run_lsp_scope_git(root.path(), &["add", "lib.rs"])?;
    crate::lsp::tests::run_lsp_scope_git(root.path(), &["commit", "-m", "base"])?;
    Ok(root)
}

#[test]
fn identity_is_deterministic_and_language_set_order_independent() {
    let first = identity("workspace-root", [LanguageId::TypeScript, LanguageId::Rust]);
    let second = identity("workspace-root", [LanguageId::Rust, LanguageId::TypeScript]);

    assert_eq!(first, second);
    assert_eq!(first.enabled_languages, ["rust", "typescript"]);
}

#[test]
fn duplicate_language_inputs_do_not_change_identity() {
    let with_duplicate = identity("workspace-root", [LanguageId::Rust, LanguageId::Rust]);
    let without_duplicate = identity("workspace-root", [LanguageId::Rust]);

    assert_eq!(with_duplicate, without_duplicate);
}

#[cfg(unix)]
#[test]
fn unix_root_spellings_that_differ_do_not_share_an_input_fingerprint() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let spell = |bytes: &[u8]| {
        LspAnalysisInputIdentity::canonical_root_spelling(Path::new(OsStr::from_bytes(bytes)))
    };
    // Negative experiment: a blanket `\` rewrite or `to_string_lossy`
    // collapses each pair to one fingerprint input.
    assert_ne!(spell(b"/w/a\\b"), spell(b"/w/a/b"));
    assert_ne!(spell(b"/w/a\xFF"), spell(b"/w/a\xFE"));
    assert_ne!(spell(b"/w/a\xFF"), spell("/w/a\u{fffd}".as_bytes()));
    assert_eq!(spell(b"/w/a"), spell(b"/w/a"));
}

#[test]
fn selected_root_remains_part_of_session_identity() {
    let first = identity("workspace-root-a", [LanguageId::Rust]);
    let second = identity("workspace-root-b", [LanguageId::Rust]);

    assert_ne!(first, second);
}

#[test]
fn every_declared_input_participates_in_identity() {
    let base = identity("workspace-root", [LanguageId::Rust]);
    let changed_revision = LspAnalysisInputIdentity {
        saved_workspace_revision: 8,
        ..base.clone()
    };
    let changed_schema = LspAnalysisInputIdentity {
        schema_version: "lsp-input-v2".to_string(),
        ..base.clone()
    };

    assert_ne!(
        changed_revision,
        identity("workspace-root", [LanguageId::Rust])
    );
    assert_ne!(
        changed_schema,
        identity("workspace-root", [LanguageId::Rust])
    );

    let changed_repository_config = LspAnalysisInputIdentity {
        repository_config_identity: Some("config:other".to_string()),
        ..base.clone()
    };
    let changed_session_options = LspAnalysisInputIdentity {
        session_options_identity: Some("session:other".to_string()),
        ..base.clone()
    };
    let changed_requested_base = LspAnalysisInputIdentity {
        requested_base: Some("origin/develop".to_string()),
        ..base.clone()
    };
    let changed_resolved_base = LspAnalysisInputIdentity {
        resolved_base: Some("def456".to_string()),
        ..base.clone()
    };
    let changed_mode = LspAnalysisInputIdentity {
        mode: Mode::Ready,
        ..base.clone()
    };
    let changed_profile = LspAnalysisInputIdentity {
        profile: "other".to_string(),
        ..base.clone()
    };
    let changed_manifest = LspAnalysisInputIdentity {
        manifest_identity: Some("manifest:other".to_string()),
        ..base.clone()
    };
    let changed_lockfile = LspAnalysisInputIdentity {
        lockfile_identity: Some("lockfile:other".to_string()),
        ..base.clone()
    };
    let changed_analyzer_version = LspAnalysisInputIdentity {
        analyzer_version: "other-version".to_string(),
        ..base
    };

    let baseline = identity("workspace-root", [LanguageId::Rust]);
    assert_ne!(changed_repository_config, baseline);
    assert_ne!(changed_session_options, baseline);
    assert_ne!(changed_requested_base, baseline);
    assert_ne!(changed_resolved_base, baseline);
    assert_ne!(changed_mode, baseline);
    assert_ne!(changed_profile, baseline);
    assert_ne!(changed_manifest, baseline);
    assert_ne!(changed_lockfile, baseline);
    assert_ne!(changed_analyzer_version, baseline);
}

#[test]
fn record_built_identity_matches_legacy_resolution_byte_for_byte() -> Result<(), String> {
    let root = committed_git_root("input-identity-git-parity")?;

    let config = LspAnalysisConfig {
        base_ref: Some("HEAD".to_string()),
        ..LspAnalysisConfig::default()
    };
    let record =
        crate::lsp::git_inputs::ResolvedGitInputs::resolve(root.path(), Some("HEAD"), None);
    let via_record = LspAnalysisInputIdentity::from_refresh_inputs_with_git(
        root.path().to_path_buf(),
        1,
        &config,
        &record,
    );
    let via_legacy =
        LspAnalysisInputIdentity::from_refresh_inputs(root.path().to_path_buf(), 1, &config);

    if via_record.resolved_base.is_none() {
        return Err("fixture must produce a resolved base".to_string());
    }
    if via_record != via_legacy || via_record.stable_id() != via_legacy.stable_id() {
        return Err(
            "record-built identity must be byte-identical to the legacy resolution path"
                .to_string(),
        );
    }
    if via_record.status_payload()["git_input_resolution"].as_str() != Some("resolved") {
        return Err("resolved identity must project the resolved label".to_string());
    }
    Ok(())
}

#[test]
fn default_base_identity_matches_legacy_resolution_byte_for_byte() -> Result<(), String> {
    // #2261 (RIPR-SPEC-0142 amendment): with no requested base, the
    // record-consuming constructor and the compatibility constructor
    // produce byte-identical identities, and the identity carries the
    // loader's resolved default-base commit.
    let root = committed_git_root("input-identity-default-base-parity")?;
    // Pin the default branch name so the loader's default-base fallback
    // resolves deterministically regardless of host git defaults.
    crate::lsp::tests::run_lsp_scope_git(root.path(), &["branch", "-M", "main"])?;

    let config = LspAnalysisConfig {
        base_ref: None,
        ..LspAnalysisConfig::default()
    };
    let record = crate::lsp::git_inputs::ResolvedGitInputs::resolve(root.path(), None, None);
    let via_record = LspAnalysisInputIdentity::from_refresh_inputs_with_git(
        root.path().to_path_buf(),
        1,
        &config,
        &record,
    );
    let via_legacy =
        LspAnalysisInputIdentity::from_refresh_inputs(root.path().to_path_buf(), 1, &config);

    let Some(resolved) = via_record.resolved_base.as_deref() else {
        return Err("default-base fixture must produce a resolved base".to_string());
    };
    let (_base, expected) = crate::analysis::resolve_default_base_commit(root.path(), None)
        .map_err(|error| format!("fixture default base must resolve: {error}"))?;
    if resolved != expected {
        return Err(format!(
            "identity resolved base {resolved} != loader default-base commit {expected}"
        ));
    }
    if via_record != via_legacy || via_record.stable_id() != via_legacy.stable_id() {
        return Err(
            "record-built default-base identity must be byte-identical to the legacy \
                 resolution path"
                .to_string(),
        );
    }
    if via_record.status_payload()["git_input_resolution"].as_str() != Some("loader_default") {
        return Err("default-base identity must project the loader_default label".to_string());
    }
    Ok(())
}

#[test]
fn status_payload_projects_loader_default_and_unresolved_labels() {
    let mut unresolved = identity("workspace-root", [LanguageId::Rust]);
    unresolved.resolved_base = None;
    assert_eq!(
        unresolved.status_payload()["git_input_resolution"].as_str(),
        Some("unresolved")
    );
    let mut loader_default = identity("workspace-root", [LanguageId::Rust]);
    loader_default.requested_base = None;
    loader_default.resolved_base = None;
    assert_eq!(
        loader_default.status_payload()["git_input_resolution"].as_str(),
        Some("loader_default")
    );
}

#[test]
fn repository_config_source_content_participates_in_refresh_identity() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-lsp-input-identity-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("clock failed: {error}"))?
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("create root failed: {error}"))?;
    let result = (|| {
        std::fs::write(
            root.join(crate::config::CONFIG_FILE_NAME),
            "[analysis]\nmode = \"draft\"\n",
        )
        .map_err(|error| format!("write first config failed: {error}"))?;
        let first = crate::config::load_for_root(&root)?;
        std::fs::write(
            root.join(crate::config::CONFIG_FILE_NAME),
            "[analysis]\nmode = \"fast\"\n",
        )
        .map_err(|error| format!("write second config failed: {error}"))?;
        let second = crate::config::load_for_root(&root)?;
        let first = LspAnalysisConfig::from_repo_config_and_options(first, None);
        let second = LspAnalysisConfig::from_repo_config_and_options(second, None);

        let first_identity = LspAnalysisInputIdentity::from_refresh_inputs(root.clone(), 1, &first);
        let second_identity =
            LspAnalysisInputIdentity::from_refresh_inputs(root.clone(), 1, &second);

        assert_ne!(
            first_identity.repository_config_identity,
            second_identity.repository_config_identity
        );
        assert_ne!(first_identity, second_identity);
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn diagnostic_profile_participates_in_refresh_identity() -> Result<(), String> {
    let root = PathBuf::from("/workspace");
    let actionable = LspAnalysisConfig {
        diagnostic_profile: LspDiagnosticProfile::Actionable,
        ..LspAnalysisConfig::default()
    };
    let mut full = actionable.clone();
    full.diagnostic_profile = LspDiagnosticProfile::Full;

    let actionable_identity =
        LspAnalysisInputIdentity::from_refresh_inputs(root.clone(), 1, &actionable);
    let full_identity = LspAnalysisInputIdentity::from_refresh_inputs(root, 1, &full);

    if actionable_identity.stable_id() == full_identity.stable_id() {
        return Err("diagnostic profile changes must invalidate input identity".to_string());
    }
    if actionable_identity.profile != "actionable" || full_identity.profile != "full" {
        return Err("input identity must retain the resolved diagnostic profile".to_string());
    }
    Ok(())
}

#[test]
fn workspace_manifest_and_lockfile_content_participate_in_identity() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-lsp-workspace-input-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("clock failed: {error}"))?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("crates/app"))
        .map_err(|error| format!("create root failed: {error}"))?;
    let result = (|| {
        std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers=[]\n")
            .map_err(|error| format!("write manifest failed: {error}"))?;
        std::fs::write(
            root.join("crates/app/Cargo.toml"),
            "[package]\nname='app'\n",
        )
        .map_err(|error| format!("write member manifest failed: {error}"))?;
        std::fs::write(root.join("Cargo.lock"), "version = 4\n")
            .map_err(|error| format!("write lockfile failed: {error}"))?;
        let config = LspAnalysisConfig::default();
        let first = LspAnalysisInputIdentity::from_refresh_inputs(root.clone(), 1, &config);
        std::fs::write(root.join("Cargo.lock"), "version = 4\n# changed\n")
            .map_err(|error| format!("rewrite lockfile failed: {error}"))?;
        let second = LspAnalysisInputIdentity::from_refresh_inputs(root.clone(), 1, &config);

        if first.lockfile_identity == second.lockfile_identity {
            return Err("lockfile content change did not change input identity".to_string());
        }
        if first.manifest_identity.is_none() || second.manifest_identity.is_none() {
            return Err("workspace manifests should produce an identity".to_string());
        }
        if first.stable_id() == second.stable_id() {
            return Err("changed workspace input retained the same stable id".to_string());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn equivalent_session_option_order_has_one_identity() {
    let first = LspAnalysisConfig::from_repo_config_and_options(
        crate::config::RiprConfig::default(),
        Some(&json!({
            "baseRef": "origin/main",
            "checkMode": "fast",
            "includeUnchangedTests": true,
        })),
    );
    let second = LspAnalysisConfig::from_repo_config_and_options(
        crate::config::RiprConfig::default(),
        Some(&json!({
            "includeUnchangedTests": true,
            "checkMode": "fast",
            "baseRef": "origin/main",
        })),
    );
    let first_identity =
        LspAnalysisInputIdentity::from_refresh_inputs(PathBuf::from("/workspace"), 1, &first);
    let second_identity =
        LspAnalysisInputIdentity::from_refresh_inputs(PathBuf::from("/workspace"), 1, &second);

    assert_eq!(first_identity, second_identity);
}

#[test]
fn stable_id_normalizes_host_separator_spelling() {
    let slash = identity("workspace/root", [LanguageId::Rust]);
    let mut backslash = identity("workspace/root", [LanguageId::Rust]);
    backslash.effective_root = PathBuf::from("workspace\\root");
    if cfg!(windows) {
        assert_eq!(slash.stable_id(), backslash.stable_id());
        assert_eq!(
            slash.canonical_identity_text(),
            backslash.canonical_identity_text()
        );
    } else {
        // On Unix `workspace\root` is a different directory name.
        assert_ne!(slash.stable_id(), backslash.stable_id());
    }
}

#[test]
fn canonical_identity_text_excludes_volatile_process_and_client_facts() {
    let id = identity("workspace-root", [LanguageId::Rust]);
    let canonical = id.canonical_identity_text().to_ascii_lowercase();
    for needle in [
        "pid=",
        "client_name",
        "clientname",
        "generated_at",
        "timestamp",
        "wall_clock",
    ] {
        assert!(
            !canonical.contains(needle),
            "canonical identity leaked volatile needle `{needle}`: {canonical}"
        );
    }
}

#[test]
fn deadlines_and_position_encoding_do_not_enter_refresh_identity() {
    use std::time::Duration;
    use tower_lsp_server::ls_types::PositionEncodingKind;

    let root = PathBuf::from("/workspace");
    let first = LspAnalysisConfig::default();
    let mut second = first.clone();
    second.git_timeout = Duration::from_millis(1);
    second.refresh_deadline = Duration::from_millis(2);
    second.position_encoding = PositionEncodingKind::UTF8;

    let first_identity = LspAnalysisInputIdentity::from_refresh_inputs(root.clone(), 1, &first);
    let second_identity = LspAnalysisInputIdentity::from_refresh_inputs(root, 1, &second);
    assert_eq!(first_identity, second_identity);
    assert_eq!(first_identity.stable_id(), second_identity.stable_id());
}

#[test]
fn session_option_semantic_flags_participate_in_identity() {
    let include_unchanged = LspAnalysisConfig::from_repo_config_and_options(
        crate::config::RiprConfig::default(),
        Some(&json!({
            "baseRef": "origin/main",
            "checkMode": "fast",
            "includeUnchangedTests": true,
        })),
    );
    let exclude_unchanged = LspAnalysisConfig::from_repo_config_and_options(
        crate::config::RiprConfig::default(),
        Some(&json!({
            "baseRef": "origin/main",
            "checkMode": "fast",
            "includeUnchangedTests": false,
        })),
    );
    let without_seams = LspAnalysisConfig::from_repo_config_and_options(
        crate::config::RiprConfig::default(),
        Some(&json!({
            "baseRef": "origin/main",
            "checkMode": "fast",
            "includeUnchangedTests": true,
            "seamDiagnostics": false,
        })),
    );
    let root = PathBuf::from("/workspace");
    let include_identity =
        LspAnalysisInputIdentity::from_refresh_inputs(root.clone(), 1, &include_unchanged);
    let exclude_identity =
        LspAnalysisInputIdentity::from_refresh_inputs(root.clone(), 1, &exclude_unchanged);
    let seams_identity = LspAnalysisInputIdentity::from_refresh_inputs(root, 1, &without_seams);
    assert_ne!(include_identity.stable_id(), exclude_identity.stable_id());
    assert_ne!(include_identity.stable_id(), seams_identity.stable_id());
}
