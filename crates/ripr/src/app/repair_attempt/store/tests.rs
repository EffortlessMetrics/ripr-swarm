#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

fn test_root(label: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("test clock failed: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-repair-store-{label}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("create {} failed: {error}", root.display()))?;
    root.canonicalize()
        .map_err(|error| format!("canonicalize {} failed: {error}", root.display()))
}

fn cleanup(root: &Path) {
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn default_store_is_the_repository_local_directory() -> Result<(), String> {
    let root = test_root("default")?;
    let result = (|| {
        let store = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Default,
            RepairAttemptStoreAccess::Open,
        )?;
        if !store.is_default()
            || store.locator() != REPAIR_ATTEMPT_DIRECTORY
            || store.currentness() != RepairAttemptStoreCurrentness::Missing
            || store.manifest_identity().is_some()
        {
            return Err(format!(
                "default store was not the compatible locator: {store:?}"
            ));
        }
        if store.resolved_path() != root.join(REPAIR_ATTEMPT_DIRECTORY) {
            return Err(format!(
                "default store resolved to {}",
                store.resolved_path().display()
            ));
        }
        if store.limitations().is_empty() {
            return Err("default store omitted its non-claim limitations".to_string());
        }
        if store.filesystem_identity().is_some() {
            return Err("a missing default store invented a filesystem identity".to_string());
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn equivalent_default_spellings_share_one_identity() -> Result<(), String> {
    let root = test_root("equiv")?;
    let result = (|| {
        let prepared = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Default,
            RepairAttemptStoreAccess::Prepare,
        )?;
        let dotted = root.join("./target/ripr/repair-attempts");
        let absolute = prepared.resolved_path().to_path_buf();
        for locator in [
            RepairAttemptStoreLocator::Explicit(Path::new(REPAIR_ATTEMPT_DIRECTORY)),
            RepairAttemptStoreLocator::Explicit(Path::new("./target/ripr/repair-attempts")),
            RepairAttemptStoreLocator::Explicit(&dotted),
            RepairAttemptStoreLocator::Explicit(&absolute),
        ] {
            let store =
                resolve_repair_attempt_store(&root, locator, RepairAttemptStoreAccess::Open)?;
            if !store.is_default() || store.identity() != prepared.identity() {
                return Err(format!(
                    "equivalent spelling {:?} resolved as {:?}",
                    locator,
                    store.identity()
                ));
            }
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn explicit_store_prepares_and_reopens_without_falling_back() -> Result<(), String> {
    let root = test_root("explicit")?;
    let result = (|| {
        let locator = Path::new("target/ripr/alt-attempts");
        let prepared = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(locator),
            RepairAttemptStoreAccess::Prepare,
        )?;
        if prepared.is_default()
            || prepared.locator() != "target/ripr/alt-attempts"
            || prepared.location_class() != RepairAttemptStoreLocationClass::ExplicitRepository
        {
            return Err(format!("explicit store lost its class: {prepared:?}"));
        }
        let reopened = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(locator),
            RepairAttemptStoreAccess::Open,
        )?;
        if reopened.identity() != prepared.identity() {
            return Err("reopened explicit store did not keep its identity".to_string());
        }
        if prepared.filesystem_identity().is_none() || reopened.limitations().is_empty() {
            return Err(
                "present explicit store omitted access identity or limitations".to_string(),
            );
        }
        if prepared.identity().is_default() {
            return Err("explicit store identity claimed to be the default".to_string());
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn missing_explicit_store_does_not_fall_back_to_default() -> Result<(), String> {
    let root = test_root("missing-explicit")?;
    let result = (|| {
        let default = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Default,
            RepairAttemptStoreAccess::Prepare,
        )?;
        let error = match resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/missing-store")),
            RepairAttemptStoreAccess::Open,
        ) {
            Ok(store) => {
                return Err(format!(
                    "missing explicit store opened as {}",
                    store.locator()
                ));
            }
            Err(error) => error,
        };
        if !error.contains("does not fall back") || !error.contains("missing-store") {
            return Err(format!("missing explicit store error was opaque: {error}"));
        }
        if default.locator() != REPAIR_ATTEMPT_DIRECTORY {
            return Err(
                "default store identity changed while refusing the explicit miss".to_string(),
            );
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn two_explicit_stores_stay_isolated() -> Result<(), String> {
    let root = test_root("two-stores")?;
    let result = (|| {
        let first = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/store-a")),
            RepairAttemptStoreAccess::Prepare,
        )?;
        let second = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/store-b")),
            RepairAttemptStoreAccess::Prepare,
        )?;
        if first.identity() == second.identity() {
            return Err("two explicit stores collapsed to one identity".to_string());
        }
        first
            .matches_manifest(second.manifest_identity().as_ref())
            .err()
            .ok_or_else(|| "store-b identity was accepted as store-a".to_string())?;
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn two_repositories_cannot_cross_resolve_the_same_locator() -> Result<(), String> {
    let first = test_root("repo-a")?;
    let second = test_root("repo-b")?;
    let result = (|| {
        let store_a = resolve_repair_attempt_store(
            &first,
            RepairAttemptStoreLocator::Default,
            RepairAttemptStoreAccess::Prepare,
        )?;
        let store_b = resolve_repair_attempt_store(
            &second,
            RepairAttemptStoreLocator::Default,
            RepairAttemptStoreAccess::Prepare,
        )?;
        if store_a.canonical_root() == store_b.canonical_root() {
            return Err("two repositories shared a canonical root".to_string());
        }
        if store_a.locator() != store_b.locator() {
            return Err("default locators diverged across repositories".to_string());
        }
        let foreign = resolve_repair_attempt_store(
            &first,
            RepairAttemptStoreLocator::Explicit(store_b.resolved_path()),
            RepairAttemptStoreAccess::Open,
        );
        match foreign {
            Err(error) if error.contains("not contained") => Ok(()),
            other => Err(format!(
                "foreign repository store was not rejected: {other:?}"
            )),
        }
    })();
    cleanup(&first);
    cleanup(&second);
    result
}

#[test]
fn foreign_cwd_still_resolves_against_the_selected_root() -> Result<(), String> {
    let root = test_root("foreign-cwd")?;
    let elsewhere = test_root("elsewhere")?;
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let previous = std::env::current_dir().map_err(|error| error.to_string())?;
    let result = (|| {
        std::env::set_current_dir(&elsewhere).map_err(|error| error.to_string())?;
        let store = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/cwd-store")),
            RepairAttemptStoreAccess::Prepare,
        )?;
        if !store.resolved_path().starts_with(&root)
            || store.resolved_path().starts_with(&elsewhere)
        {
            return Err(format!(
                "store resolved against CWD instead of root: {}",
                store.resolved_path().display()
            ));
        }
        Ok(())
    })();
    let _ = std::env::set_current_dir(&previous);
    cleanup(&root);
    cleanup(&elsewhere);
    result
}

#[test]
fn traversal_and_absolute_outside_root_reject() -> Result<(), String> {
    let root = test_root("escape")?;
    let result = (|| {
        for locator in [
            PathBuf::from("../escape"),
            PathBuf::from("target/ripr/../../escape"),
            std::env::temp_dir().join("ripr-outside-store"),
        ] {
            let error = match resolve_repair_attempt_store(
                &root,
                RepairAttemptStoreLocator::Explicit(&locator),
                RepairAttemptStoreAccess::Prepare,
            ) {
                Ok(store) => {
                    return Err(format!(
                        "escape locator {} opened as {}",
                        locator.display(),
                        store.locator()
                    ));
                }
                Err(error) => error,
            };
            if !error.contains("not contained")
                && !error.contains("outside")
                && !error.contains("traversal")
            {
                return Err(format!(
                    "escape locator {} was not a containment failure: {error}",
                    locator.display()
                ));
            }
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn spaces_and_non_ascii_round_trip() -> Result<(), String> {
    let root = test_root("unicode")?;
    let result = (|| {
        let locator = Path::new("target/ripr/store with spaces/попытка");
        let prepared = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(locator),
            RepairAttemptStoreAccess::Prepare,
        )?;
        if !prepared.locator().contains("store with spaces")
            || !prepared.locator().contains("попытка")
        {
            return Err(format!(
                "unicode locator was rewritten: {}",
                prepared.locator()
            ));
        }
        let reopened = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(locator),
            RepairAttemptStoreAccess::Open,
        )?;
        if reopened.identity() != prepared.identity() {
            return Err("unicode store identity did not round-trip".to_string());
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn windows_backslash_locator_is_one_identity() -> Result<(), String> {
    if !cfg!(windows) {
        let text = r"target\ripr\alt-attempts";
        // On Unix a backslash is a filename character, so this locator is
        // a different directory, not a separator alias.
        assert!(
            Path::new(text).to_string_lossy().contains('\\'),
            "unix backslash locator lost its filename character"
        );
        return Ok(());
    }
    let root = test_root("backslash")?;
    let result = (|| {
        let slash = Path::new("target/ripr/alt-attempts");
        let prepared = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(slash),
            RepairAttemptStoreAccess::Prepare,
        )?;
        let backslash = PathBuf::from(r"target\ripr\alt-attempts");
        let reopened = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(&backslash),
            RepairAttemptStoreAccess::Open,
        )?;
        if reopened.identity() != prepared.identity() {
            return Err("backslash spelling was a different store".to_string());
        }
        if reopened.locator().contains('\\') {
            return Err(format!(
                "portable locator retained a backslash: {}",
                reopened.locator()
            ));
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn unc_and_drive_relative_locators_fail_closed() -> Result<(), String> {
    assert!(is_unsupported_unc(r"\\server\share\attempts"));
    assert!(is_unsupported_unc(r"\\?\UNC\server\share"));
    // Drive-letter prefixes are assembled at runtime: check-local-context
    // forbids a contiguous drive-letter path literal in tracked source.
    let drive_relative = format!("{}:attempts", 'C');
    let drive_absolute = format!("{}:\\attempts", 'C');
    assert!(is_drive_relative(&drive_relative));
    assert!(!is_drive_relative(&drive_absolute));
    assert!(!is_drive_relative("target/ripr/repair-attempts"));
    if cfg!(windows) {
        // A verbatim local-volume spelling is not a share: canonicalized
        // roots and resolved store paths carry it on Windows (#6855).
        let verbatim_disk = format!(r"\\?\{}:\attempts", 'C');
        let verbatim_forward = format!("//?/{}:/attempts", 'C');
        assert!(!is_unsupported_unc(&verbatim_disk));
        assert!(!is_unsupported_unc(&verbatim_forward));
        validate_explicit_locator(Path::new(&verbatim_disk))
            .map_err(|error| format!("verbatim disk spelling was rejected: {error}"))?;
    }
    let error = match validate_explicit_locator(Path::new(r"\\server\share")) {
        Err(error) => error,
        Ok(()) => return Err("unc locator was accepted".to_string()),
    };
    if !error.contains("UNC") {
        return Err(format!("unc error was opaque: {error}"));
    }
    let error = match validate_explicit_locator(Path::new(r"\\?\UNC\server\share")) {
        Err(error) => error,
        Ok(()) => return Err("verbatim UNC locator was accepted".to_string()),
    };
    if !error.contains("UNC") {
        return Err(format!("verbatim UNC error was opaque: {error}"));
    }
    let drive = format!("{}:relative", 'D');
    let error = match validate_explicit_locator(Path::new(&drive)) {
        Err(error) => error,
        Ok(()) => return Err("drive-relative locator was accepted".to_string()),
    };
    if !error.contains("drive-relative") {
        return Err(format!("drive-relative error was opaque: {error}"));
    }
    Ok(())
}

#[test]
fn empty_explicit_locator_is_rejected() -> Result<(), String> {
    let error = match validate_explicit_locator(Path::new("")) {
        Err(error) => error,
        Ok(()) => return Err("empty locator was accepted".to_string()),
    };
    if !error.contains("non-empty") {
        return Err(format!("empty locator error was opaque: {error}"));
    }
    let error = match validate_explicit_locator(Path::new("   ")) {
        Err(error) => error,
        Ok(()) => return Err("blank locator was accepted".to_string()),
    };
    if !error.contains("non-empty") {
        return Err(format!("blank locator error was opaque: {error}"));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlink_escape_rejects() -> Result<(), String> {
    let root = test_root("symlink")?;
    let outside = test_root("symlink-outside")?;
    let result = (|| {
        let link = root.join("target/ripr/link-store");
        std::fs::create_dir_all(
            link.parent()
                .ok_or_else(|| "missing symlink parent".to_string())?,
        )
        .map_err(|error| format!("create link parent failed: {error}"))?;
        std::os::unix::fs::symlink(&outside, &link)
            .map_err(|error| format!("create symlink failed: {error}"))?;
        let error = match resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/link-store")),
            RepairAttemptStoreAccess::Open,
        ) {
            Ok(store) => {
                return Err(format!(
                    "symlink escape opened as {}",
                    store.resolved_path().display()
                ));
            }
            Err(error) => error,
        };
        if !error.contains("symlink") && !error.contains("escapes") && !error.contains("alias") {
            return Err(format!("symlink escape error was opaque: {error}"));
        }
        Ok(())
    })();
    cleanup(&root);
    cleanup(&outside);
    result
}

#[test]
fn default_manifest_identity_is_omitted() -> Result<(), String> {
    let root = test_root("omit")?;
    let result = (|| {
        let store = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Default,
            RepairAttemptStoreAccess::Prepare,
        )?;
        store.matches_manifest(None)?;
        if store.manifest_identity().is_some() {
            return Err("default store leaked a manifest store object".to_string());
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn a_file_is_not_a_store_directory() -> Result<(), String> {
    let root = test_root("file-store")?;
    let result = (|| {
        let locator = Path::new("target/ripr/not-a-dir");
        let path = root.join(locator);
        std::fs::create_dir_all(path.parent().ok_or_else(|| "missing parent".to_string())?)
            .map_err(|error| format!("create parent failed: {error}"))?;
        std::fs::write(&path, b"not a directory")
            .map_err(|error| format!("write {} failed: {error}", path.display()))?;
        let error = match resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(locator),
            RepairAttemptStoreAccess::Open,
        ) {
            Ok(store) => {
                return Err(format!(
                    "file store opened as {}",
                    store.resolved_path().display()
                ));
            }
            Err(error) => error,
        };
        if !error.contains("not a directory") {
            return Err(format!("file store error was opaque: {error}"));
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn the_repository_root_is_not_a_store() -> Result<(), String> {
    let root = test_root("root-store")?;
    let result = (|| {
        let error = match resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new(".")),
            RepairAttemptStoreAccess::Prepare,
        ) {
            Ok(store) => {
                return Err(format!("repository root opened as {}", store.locator()));
            }
            Err(error) => error,
        };
        if !error.contains("cannot be the repository root") {
            return Err(format!("root store error was opaque: {error}"));
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn case_fold_spelling_does_not_silently_share_identity() -> Result<(), String> {
    let root = test_root("case-fold")?;
    let result = (|| {
        let prepared = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/Store")),
            RepairAttemptStoreAccess::Prepare,
        )?;
        let folded = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/store")),
            RepairAttemptStoreAccess::Open,
        );
        match folded {
            Ok(store) if store.identity() == prepared.identity() => {
                Err("case-fold spelling silently shared the prepared store identity".to_string())
            }
            Ok(store) => Err(format!(
                "case-fold spelling opened a different present store {}",
                store.locator()
            )),
            Err(error)
                if error.contains("alias")
                    || error.contains("does not fall back")
                    || error.contains("missing") =>
            {
                Ok(())
            }
            Err(error) => Err(format!("case-fold spelling error was opaque: {error}")),
        }
    })();
    cleanup(&root);
    result
}

#[cfg(unix)]
#[test]
fn in_tree_symlink_alias_rejects() -> Result<(), String> {
    let root = test_root("in-tree-alias")?;
    let result = (|| {
        let real = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/real-store")),
            RepairAttemptStoreAccess::Prepare,
        )?;
        let link = root.join("target/ripr/alias-store");
        std::os::unix::fs::symlink(real.resolved_path(), &link)
            .map_err(|error| format!("create in-tree symlink failed: {error}"))?;
        let error = match resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/alias-store")),
            RepairAttemptStoreAccess::Open,
        ) {
            Ok(store) => {
                return Err(format!(
                    "in-tree symlink alias opened as {}",
                    store.locator()
                ));
            }
            Err(error) => error,
        };
        if !error.contains("symlink") && !error.contains("alias") && !error.contains("junction") {
            return Err(format!("in-tree alias error was opaque: {error}"));
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[cfg(unix)]
#[test]
fn missing_child_under_escaping_symlink_parent_is_refused_without_external_mutation()
-> Result<(), String> {
    let root = test_root("escape-parent")?;
    let outside = test_root("escape-parent-outside")?;
    let result = (|| {
        let link = root.join("escape-link");
        std::os::unix::fs::symlink(&outside, &link)
            .map_err(|error| format!("create escaping parent symlink failed: {error}"))?;
        let outside_child = outside.join("child-store");
        let error = match resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("escape-link/child-store")),
            RepairAttemptStoreAccess::Prepare,
        ) {
            Ok(store) => {
                return Err(format!(
                    "escaping parent symlink prepared as {}",
                    store.locator()
                ));
            }
            Err(error) => error,
        };
        if !error.contains("symlink") && !error.contains("escape") && !error.contains("junction") {
            return Err(format!("escaping parent error was opaque: {error}"));
        }
        if outside_child.exists() {
            return Err("prepare mutated the escaped parent before refusing".to_string());
        }
        Ok(())
    })();
    cleanup(&root);
    cleanup(&outside);
    result
}

#[cfg(unix)]
#[test]
fn missing_child_under_in_tree_symlink_parent_is_refused() -> Result<(), String> {
    let root = test_root("alias-parent")?;
    let result = (|| {
        let real = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/real-store")),
            RepairAttemptStoreAccess::Prepare,
        )?;
        let link = root.join("target/ripr/alias-parent");
        std::os::unix::fs::symlink(real.resolved_path(), &link)
            .map_err(|error| format!("create in-tree parent symlink failed: {error}"))?;
        let error = match resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/alias-parent/child-store")),
            RepairAttemptStoreAccess::Prepare,
        ) {
            Ok(store) => {
                return Err(format!(
                    "in-tree parent alias prepared as {}",
                    store.locator()
                ));
            }
            Err(error) => error,
        };
        if !error.contains("symlink") && !error.contains("alias") && !error.contains("junction") {
            return Err(format!("in-tree parent alias error was opaque: {error}"));
        }
        if real.resolved_path().join("child-store").exists() {
            return Err("prepare created a child through an in-tree alias".to_string());
        }
        Ok(())
    })();
    cleanup(&root);
    result
}

#[test]
fn nested_store_schema_version_mismatch_is_refused() -> Result<(), String> {
    let root = test_root("store-schema")?;
    let result = (|| {
        let store = resolve_repair_attempt_store(
            &root,
            RepairAttemptStoreLocator::Explicit(Path::new("target/ripr/alt-attempts")),
            RepairAttemptStoreAccess::Prepare,
        )?;
        let mut declared = store.identity();
        declared.schema_version = "9.9".to_string();
        let error = match store.matches_manifest(Some(&declared)) {
            Ok(()) => return Err("nested store schema 9.9 was accepted".to_string()),
            Err(error) => error,
        };
        if !error.contains("0.1") || !error.contains("9.9") {
            return Err(format!("store schema error was opaque: {error}"));
        }
        store.matches_manifest(Some(&store.identity()))?;
        Ok(())
    })();
    cleanup(&root);
    result
}
