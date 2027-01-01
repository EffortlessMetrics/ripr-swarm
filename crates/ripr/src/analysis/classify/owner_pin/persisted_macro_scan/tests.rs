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
fn a_repeat_check_reads_only_the_edited_file_for_matches_bindings() -> Result<(), String> {
    // #11613: every check parsed each file that may rebind `matches!`. Each
    // check has its own index, so only the stored scans can spare them.
    let root = scratch("matches-reuse")?;
    let one_worker = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .map_err(|error| error.to_string())?;
    let check = |files: &[&str]| {
        let mut index = crate::analysis::rust_index::RustIndex::default();
        index.drop_in_manifests = crate::analysis::facts::drop_in::DropInManifests::new(&root);
        for (number, source) in files.iter().enumerate() {
            let path = PathBuf::from(format!("src/file{number}.rs"));
            index.insert_file_only(
                path.clone(),
                crate::analysis::facts::FileFacts {
                    path,
                    source: (*source).into(),
                    ..Default::default()
                },
            );
        }
        // The scan may fan out and the count is per thread, so one worker
        // runs all of it.
        one_worker.install(|| {
            let _ = take_binding_free_index_count();
            let sites = super::super::OwnerPinSyntax::matches_binding_sites(&index).to_vec();
            (sites, take_binding_free_index_count())
        })
    };
    let wrapper = "macro_rules! check { ($e:expr) => { assert!($e) }; }\n#[test]\nfn t() { check!(1 == 1); }\n";
    let edited = "macro_rules! check { ($e:expr) => { assert!($e) }; }\n#[test]\nfn t() { check!(2 == 2); }\n";
    let rebinds = "macro_rules! matches { ($e:expr) => {}; }\n";
    let first = check(&[wrapper, rebinds]);
    let repeat = check(&[wrapper, rebinds]);
    let after_edit = check(&[edited, rebinds]);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(first.0.len(), 1, "the redefinition is found");
    assert_eq!(first.0[0].0, PathBuf::from("src/file1.rs"));
    assert_eq!(first.1, 2, "the first check parses both files");
    assert_eq!((&repeat.0, repeat.1), (&first.0, 0));
    assert_eq!((&after_edit.0, after_edit.1), (&first.0, 1));
    Ok(())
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

/// [`SOURCE`] imports `pretty_assertions::assert_eq`. A workspace package of
/// that name owns the import, so the scan asks the package question and its
/// answer matters.
fn packages(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn package_scan(
    cache: Option<&RepoMacroSiteScanCache>,
    packages: &BTreeSet<String>,
) -> (Sites, Sites, usize) {
    let names = names();
    let _ = take_binding_free_index_count();
    let (union, singletons) = trusted_macro_binding_site_sets_reused(
        cache,
        SOURCE,
        packages,
        &names,
        &names,
        &|_, _| true,
        &|_| true,
    );
    (union, singletons, take_binding_free_index_count())
}

#[test]
fn a_package_the_file_never_names_does_not_rescan_it() -> Result<(), String> {
    let dir = scratch("unasked-package")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let narrow = packages(&["app", "pretty-assertions"]);
    let wide = packages(&["app", "pretty-assertions", "fixture-crate"]);
    let cold = package_scan(Some(&cache), &narrow);
    let reused = package_scan(Some(&cache), &wide);
    let _ = std::fs::remove_dir_all(&dir);
    let expected = package_scan(None, &wide);
    assert!(cold.2 > 0, "the first scan parses the file");
    assert_eq!(reused.2, 0, "the wider package list reuses the scan");
    assert_eq!((reused.0, reused.1), (expected.0, expected.1));
    Ok(())
}

#[test]
fn a_package_the_file_names_rescans_when_its_answer_changes() -> Result<(), String> {
    let dir = scratch("asked-package")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let without = packages(&["app"]);
    let with = packages(&["app", "pretty-assertions"]);
    let first = package_scan(Some(&cache), &without);
    let changed = package_scan(Some(&cache), &with);
    let _ = std::fs::remove_dir_all(&dir);
    let expected = package_scan(None, &with);
    // Without this, a replay that ignored the package answers would pass too.
    assert_ne!((&first.0, &first.1), (&expected.0, &expected.1));
    assert!(changed.2 > 0, "a changed package answer rescans");
    assert_eq!((changed.0, changed.1), (expected.0, expected.1));
    Ok(())
}

#[test]
fn each_index_of_one_check_keeps_its_own_answers() -> Result<(), String> {
    // #11613: a check asks about one file with several indexes, whose answers
    // differ. With one entry per file only the first index's answers were
    // stored, so every later check parsed the file again for the others.
    let dir = scratch("answer-sets")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let answers = [(true, true), (false, true), (true, false)];
    let first: Vec<_> = answers
        .iter()
        .map(|&(module, drop_in)| reused(&cache, module, drop_in))
        .collect();
    let repeat: Vec<_> = answers
        .iter()
        .map(|&(module, drop_in)| reused(&cache, module, drop_in))
        .collect();
    let _ = std::fs::remove_dir_all(&dir);
    for (&(module, drop_in), (cold, warm)) in answers.iter().zip(first.into_iter().zip(repeat)) {
        let expected = fresh(module, drop_in);
        assert!(cold.2 > 0, "each new set of answers scans the file");
        assert_eq!((cold.0, cold.1), expected);
        assert_eq!(warm.2, 0, "a repeated set of answers is served");
        assert_eq!((warm.0, warm.1), expected);
    }
    Ok(())
}

#[test]
fn a_file_keeps_a_bounded_number_of_answer_sets() -> Result<(), String> {
    let dir = scratch("answer-set-limit")?;
    let cache = RepoMacroSiteScanCache::at_dir(dir.clone());
    let names = names();
    // One module declaration per line, so each run answers differently.
    let source = "#[macro_use]\nmod a;\n#[macro_use]\nmod b;\n#[macro_use]\nmod c;\n#[test]\nfn t() {\n    assert_eq!(1, 1);\n}\n";
    let scan = |cache: Option<&RepoMacroSiteScanCache>, bits: usize| {
        trusted_macro_binding_site_sets_reused(
            cache,
            source,
            &BTreeSet::new(),
            &names,
            &names,
            &|line, _| bits >> (line / 2) & 1 == 1,
            &|_| true,
        )
    };
    let served: Vec<_> = (0..8).map(|bits| scan(Some(&cache), bits)).collect();
    let stored = std::fs::read_dir(cache.entry_dir().0)
        .map(|entries| entries.count())
        .unwrap_or(0);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(stored, STORED_ANSWER_SETS);
    for (bits, served) in served.into_iter().enumerate() {
        assert_eq!(served, scan(None, bits), "answers {bits:03b}");
    }
    Ok(())
}
