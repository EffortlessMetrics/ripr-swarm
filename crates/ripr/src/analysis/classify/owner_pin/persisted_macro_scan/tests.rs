#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]
use super::*;
use crate::analysis::syntax::take_binding_free_index_count;

/// A file whose scan asks both callbacks: a `#[macro_use]` module
/// declaration and a drop-in assertion import.
const SOURCE: &str = "#[macro_use]\nmod helpers;\nuse pretty_assertions::assert_eq;\n\n#[test]\nfn t() {\n    assert_eq!(1, 1);\n}\n";

/// Two imports of one drop-in crate, so a single scan of the file asks the
/// drop-in question twice.
const TWO_IMPORTS: &str = "use pretty_assertions::assert_eq;\nuse pretty_assertions::assert_ne;\n\n#[test]\nfn t() {\n    assert_eq!(1, 1);\n    assert_ne!(1, 2);\n}\n";

fn names() -> Vec<&'static str> {
    vec!["assert", "assert_eq", "assert_ne"]
}

fn scratch(label: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-persisted-macro-scan-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).map_err(|error| format!("create scratch: {error}"))?;
    Ok(dir)
}

fn fresh(module: bool, drop_in: bool) -> (Sites, Sites) {
    let names = names();
    trusted_macro_binding_site_sets(
        SOURCE,
        &BTreeSet::new(),
        &names,
        &names,
        &|_, _| module,
        &|_| drop_in,
    )
}

fn reused(cache: &RepoMacroSiteScanCache, module: bool, drop_in: bool) -> (Sites, Sites, usize) {
    let names = names();
    let _ = take_binding_free_index_count();
    let (union, singletons) = trusted_macro_binding_site_sets_reused(
        Some(cache),
        SOURCE,
        &BTreeSet::new(),
        &names,
        &names,
        &|_, _| module,
        &|_| drop_in,
    );
    (union, singletons, take_binding_free_index_count())
}

#[test]
fn the_fixture_asks_both_callbacks_and_their_answers_matter() {
    // Without this, a replay check that ignored the answers would pass too.
    assert_ne!(fresh(true, true), fresh(false, true));
    assert_ne!(fresh(true, true), fresh(true, false));
}

#[test]
fn a_replayed_scan_serves_the_fresh_result_without_parsing() -> Result<(), String> {
    let dir = scratch("replay")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let cold = reused(&cache, true, false);
    let warm = reused(&cache, true, false);
    let _ = std::fs::remove_dir_all(&dir);
    let expected = fresh(true, false);
    assert_eq!((cold.0, cold.1), expected);
    assert!(cold.2 > 0, "the cold run scans the parsed file");
    assert_eq!((warm.0, warm.1), expected);
    assert_eq!(warm.2, 0, "the warm run reuses the stored scan");
    Ok(())
}

#[test]
fn a_changed_answer_rescans_to_the_fresh_result() -> Result<(), String> {
    let dir = scratch("changed")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let _ = reused(&cache, true, false);
    let module_changed = reused(&cache, false, false);
    let drop_in_changed = reused(&cache, true, true);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((module_changed.0, module_changed.1), fresh(false, false));
    assert!(module_changed.2 > 0, "a changed module answer rescans");
    assert_eq!((drop_in_changed.0, drop_in_changed.1), fresh(true, true));
    assert!(drop_in_changed.2 > 0, "a changed drop-in answer rescans");
    Ok(())
}

#[test]
fn an_inconsistent_callback_stores_nothing() -> Result<(), String> {
    let dir = scratch("inconsistent")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let names = names();
    let asked = Cell::new(0_usize);
    // Answers the same question differently each time it is asked.
    let flipping = |_: &str| {
        asked.set(asked.get() + 1);
        asked.get().is_multiple_of(2)
    };
    let _ = trusted_macro_binding_site_sets_reused(
        Some(&cache),
        TWO_IMPORTS,
        &BTreeSet::new(),
        &names,
        &names,
        &|_, _| true,
        &flipping,
    );
    let stored = std::fs::read_dir(cache.entry_dir().0)
        .map(|entries| entries.count())
        .unwrap_or(0);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        asked.get() >= 2,
        "the fixture must ask the drop-in question twice"
    );
    assert_eq!(stored, 0, "an unreplayable trace is not stored");
    Ok(())
}
