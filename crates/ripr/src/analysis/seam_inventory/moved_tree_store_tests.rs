//! A classified walk whose tree moved before the store is not cached, and an
//! entry holding currentness-withdrawn evidence is a miss.
//!
//! The evidence pass reads the tree again after the hashing read, so an edit
//! during the walk can shape the result while the key still names the bytes
//! hashed before it. Replaying that result on a later stable tree served
//! withdrawn (all-opaque) evidence or dropped test targets.

use super::*;

/// Removes the fixture root on every exit path, including a returned error.
struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SOURCE: &str =
    "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n";
const WEAK_TEST: &str =
    "#[test]\nfn discount_runs() {\n    let _ = demo::foo::discount(5, 3);\n}\n";
const STRONG_TEST: &str =
    "#[test]\nfn discount_runs() {\n    assert!(demo::foo::discount(3, 3));\n}\n";

fn fixture(label: &str) -> Result<TempRoot, String> {
    let guard = TempRoot(make_tempdir(label)?);
    let root = guard.0.clone();
    write_file(
        &root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write_file(&root.join("src/lib.rs"), "pub mod foo;\n")?;
    write_file(&root.join("src/foo.rs"), SOURCE)?;
    write_file(&root.join("tests/foo_test.rs"), WEAK_TEST)?;
    Ok(guard)
}

#[test]
fn given_edit_during_walk_then_result_is_not_cached() -> Result<(), String> {
    let guard = fixture("moved-before-store")?;
    let root = guard.0.clone();
    let test_path = root.join("tests/foo_test.rs");
    let edited = test_path.clone();
    between_passes::install_before_store(&root, move || {
        let _ = std::fs::write(&edited, STRONG_TEST);
    });
    let moved = inventory_classified_seams_at(&root)?;
    if moved.is_empty() {
        return Err("fixture must classify at least one seam".into());
    }
    let after_moved = list_cache_entries(&root)?.len();
    if after_moved != 0 {
        return Err(format!(
            "a walk whose tree moved before the store must not be cached, found {after_moved} entries"
        ));
    }
    // Control: on the now stable tree the walk is cached exactly once.
    let stable = inventory_classified_seams_at(&root)?;
    let after_stable = list_cache_entries(&root)?.len();
    if stable.is_empty() || after_stable != 1 {
        return Err(format!(
            "a walk on a stable tree is cached once, found {after_stable}"
        ));
    }
    Ok(())
}

/// The Unix stat signature carries ctime, so an edit undone before the walk
/// finished still refuses the store even though the bytes hash as before.
#[cfg(unix)]
#[test]
fn given_edit_undone_during_walk_then_result_is_not_cached() -> Result<(), String> {
    let guard = fixture("undone-before-store")?;
    let root = guard.0.clone();
    let test_path = root.join("tests/foo_test.rs");
    let edited = test_path.clone();
    between_passes::install_before_store(&root, move || {
        let _ = std::fs::write(&edited, STRONG_TEST);
        let _ = std::fs::write(&edited, WEAK_TEST);
    });
    inventory_classified_seams_at(&root)?;
    let after_undone = list_cache_entries(&root)?.len();
    let bytes = std::fs::read_to_string(&test_path).map_err(|err| err.to_string())?;
    if bytes != WEAK_TEST {
        return Err("the hook must restore the hashed bytes".into());
    }
    if after_undone != 0 {
        return Err(format!(
            "an edit undone during the walk must not be cached, found {after_undone} entries"
        ));
    }
    Ok(())
}

#[test]
fn given_withdrawn_entry_when_inventory_loads_then_it_is_a_miss() -> Result<(), String> {
    // The key embeds the process-wide seam limit; hold its mutators so a
    // concurrent pilot test cannot move it between the reads (#12421).
    let _seam_limit_mutators = hold_seam_limit_mutators();
    let guard = fixture("withdrawn-entry")?;
    let root = guard.0.clone();
    let key = workspace_cache_key_at_with_config(&root, &RiprConfig::default())?;
    let cache = RepoSeamFactCache::at(&root);
    let healthy = inventory_classified_seams_at(&root)?;
    if healthy.is_empty()
        || healthy
            .iter()
            .any(|entry| test_grip_evidence::is_currentness_withdrawn(&entry.evidence))
    {
        return Err("a stable walk must classify seams without withdrawal".into());
    }
    let mut withdrawn = healthy.clone();
    for entry in &mut withdrawn {
        test_grip_evidence::EvidencePass::withdraw_target_bearing_evidence(std::slice::from_mut(
            &mut entry.evidence,
        ));
    }
    if !withdrawn
        .iter()
        .all(|entry| test_grip_evidence::is_currentness_withdrawn(&entry.evidence))
    {
        return Err("withdrawal must be recognised on every seam".into());
    }
    // Write the entry the way the unguarded store did: through the real store.
    cache.store_classified_seams_with_limit_and_fallback(&key, &withdrawn, None, &[], 20_000)?;
    let loaded = cache.load_classified_seams_with_fallback(&key)?;
    if !matches!(loaded, CacheLoad::Hit(_)) {
        return Err("fixture must persist the withdrawn entry".into());
    }
    if !matches!(reject_stand_in_entry(loaded), CacheLoad::Miss) {
        return Err("an entry holding withdrawn evidence must be a miss".into());
    }
    // The rerun recomputes real evidence and replaces the entry.
    let rerun = inventory_classified_seams_at(&root)?;
    let control = reject_stand_in_entry(cache.load_classified_seams_with_fallback(&key)?);
    if rerun
        .iter()
        .any(|entry| test_grip_evidence::is_currentness_withdrawn(&entry.evidence))
    {
        return Err("the rerun must not replay withdrawn evidence".into());
    }
    match control {
        CacheLoad::Hit((seams, ..)) if seams.len() == healthy.len() => Ok(()),
        _ => Err("the recomputed entry must hit".into()),
    }
}

/// #10166: the portable workspace identity is folded beside the key, before
/// the classification walk, so an in-root Cargo configuration edit during the
/// walk cannot make the identity describe a newer tree than the one hashed.
#[test]
fn given_config_edit_during_walk_then_portable_identity_describes_the_hashed_tree()
-> Result<(), String> {
    let guard = fixture("portable-identity-mid-walk")?;
    let root = guard.0.clone();
    // Self-contained Cargo inputs, so the identity is described, not withheld.
    write_file(
        &root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write_file(&root.join("Cargo.lock"), "# lock\n")?;
    write_file(&root.join(".cargo/config.toml"), "[env]\nBEFORE = \"1\"\n")?;
    let config = RiprConfig::default();
    let rust_config = &config.languages().rust;
    let before = crate::analysis::seam_cache::portable_workspace_identity(&root, rust_config)
        .ok_or("a self-contained tree has an identity before the walk")?;
    let edited = root.join(".cargo/config.toml");
    between_passes::install_before_store(&root, move || {
        let _ = std::fs::write(&edited, "[env]\nDURING_THE_WALK = \"1\"\n");
    });
    let report = inventory_classified_seams_report_at_with_config(&root, &config)?;
    let after = crate::analysis::seam_cache::portable_workspace_identity(&root, rust_config)
        .ok_or("a self-contained tree has an identity after the edit")?;
    if before == after {
        return Err("the hook's configuration edit must move the identity".into());
    }
    if report.portable_workspace_identity.as_deref() != Some(before.as_str()) {
        return Err(format!(
            "the identity must describe the tree hashed before the walk, got {:?}",
            report.portable_workspace_identity
        ));
    }
    Ok(())
}

/// A read file that really changed mid-pass withdraws every seam, so the pass
/// must say the inventory is incomplete. Without the limitation the badge and
/// pilot read the all-opaque seams as a finished run with nothing to act on.
#[test]
fn given_edit_during_pass_then_withdrawal_is_a_pass_limitation() -> Result<(), String> {
    use crate::analysis_outcome::AnalysisLimitationKind;

    let guard = fixture("withdrawn-limitation")?;
    let root = guard.0.clone();
    let files = [
        PathBuf::from("src/foo.rs"),
        PathBuf::from("src/lib.rs"),
        PathBuf::from("tests/foo_test.rs"),
    ];
    let index = rust_index::build_index(&root, &files)?;
    let seams = inventory_seams_from_index(&files[..1], &index);
    let pass = test_grip_evidence::EvidencePass::new(&index);
    let mut evidence = pass.evidence_for(&seams);
    if seams.is_empty() || pass.tracked_path_count() == 0 {
        return Err("the pass must admit at least one test target".into());
    }
    // Control: nothing changed, so nothing is withdrawn or reported.
    if !pass.finalize_filesystem_currentness() || !pass.limitations()?.is_empty() {
        return Err("an unchanged tree must not report a limitation".into());
    }

    write_file(&root.join("tests/foo_test.rs"), STRONG_TEST)?;
    if pass.finalize_filesystem_currentness() {
        return Err("the edited test file must fail the recapture".into());
    }
    test_grip_evidence::EvidencePass::withdraw_target_bearing_evidence(&mut evidence);

    let limitations = pass.limitations()?;
    let [limitation] = limitations.as_slice() else {
        return Err(format!("expected one limitation, got {limitations:?}"));
    };
    if limitation.kind != AnalysisLimitationKind::ProducerFailure
        || limitation.bounded_detail.as_deref()
            != Some(test_grip_evidence::FILESYSTEM_CURRENTNESS_WITHDRAWN)
    {
        return Err(format!(
            "the limitation must name the withdrawal: {limitation:?}"
        ));
    }
    let classified = classify_seams_retaining(
        &seams,
        &evidence,
        crate::analysis::witness::repo_adapter_input(true),
    );
    let refusal = refuse_withdrawn_evidence(&classified, "pilot");
    if !refusal
        .as_ref()
        .is_err_and(|error| error.starts_with("pilot refused: Evidence withdrawn"))
    {
        return Err(format!("withdrawn seams must be refused: {refusal:?}"));
    }
    Ok(())
}
