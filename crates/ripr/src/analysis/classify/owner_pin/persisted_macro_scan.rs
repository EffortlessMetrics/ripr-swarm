//! Cross-run reuse of one file's workspace macro-site scan (#11613).
//!
//! [`scan_macro_sites`](super::scan_macro_sites) asks
//! [`trusted_macro_binding_site_sets`] for each candidate file on every run,
//! and the narrowed run's withheld-file fold
//! ([`WithheldMacroBindings::absorb_with_stored_scans`](super::WithheldMacroBindings::absorb_with_stored_scans))
//! asks it for every file it withholds (#13754), under its own name inputs.
//! That parse and walk is a pure function of the file text, the name inputs
//! and the answers of its three context questions: whether a root names a
//! workspace package, whether a `mod` declaration resolved and whether a
//! drop-in crate verified. This wrapper records every distinct question with
//! its answer, stores the result under the text and name inputs, one entry for
//! each of the first few sets of answers, and on a later scan serves an entry
//! only when every question it recorded still gets the recorded answer. A scan that asked the same questions and got the same
//! answers took the same path, so the served sites are the ones a fresh scan
//! returns; a set of answers not stored yet rescans.
//!
//! The package list is asked, not keyed. One check builds indexes over
//! different file sets, whose lists differ by packages most files never
//! name; a keyed list made each index scan every file again (#13738).
//!
//! A callback that answered one question two ways within one scan makes the
//! trace unreplayable, so nothing is stored for it.

use crate::analysis::seam_cache::{
    PersistedMacroSiteScan, RepoMacroSiteScanCache, macro_site_scan_key,
};
use crate::analysis::syntax::{
    MacroBindingSite, names_workspace_package, trusted_macro_binding_site_sets,
    trusted_macro_binding_site_sets_asking,
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

type Sites = Vec<(String, MacroBindingSite)>;

/// How many different sets of answers one text and name list keeps. A check
/// asks with a few indexes; past the limit the scan runs from source.
const STORED_ANSWER_SETS: usize = 4;

/// The entry name of answer set `slot`; the first keeps the bare key.
fn answer_set_key(key: &str, slot: usize) -> String {
    match slot {
        0 => key.to_owned(),
        slot => format!("{key}-{slot}"),
    }
}

/// The process-wide cache handle for `workspace_root`, so the cache base's
/// trust probe runs once per root rather than once per file.
pub(super) fn macro_site_scan_cache(workspace_root: &Path) -> Arc<RepoMacroSiteScanCache> {
    static CACHES: OnceLock<Mutex<HashMap<PathBuf, Arc<RepoMacroSiteScanCache>>>> = OnceLock::new();
    let cache = RepoMacroSiteScanCache::at(workspace_root);
    let dir = cache.entry_dir().0;
    let mut caches = CACHES
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    Arc::clone(caches.entry(dir).or_insert_with(|| Arc::new(cache)))
}

/// [`trusted_macro_binding_site_sets`], served from `cache` when a stored
/// scan of the same text and names replays exactly.
pub(super) fn trusted_macro_binding_site_sets_reused(
    cache: Option<&RepoMacroSiteScanCache>,
    source: &str,
    packages: &BTreeSet<String>,
    trusted: &[&str],
    singleton_names: &[&str],
    module_resolved: &dyn Fn(usize, &str) -> bool,
    drop_in_verified: &dyn Fn(&str) -> bool,
) -> (Sites, Sites) {
    let Some(cache) = cache else {
        return trusted_macro_binding_site_sets(
            source,
            packages,
            trusted,
            singleton_names,
            module_resolved,
            drop_in_verified,
        );
    };
    let names_package = |root: &str| names_workspace_package(packages, root);
    let key = macro_site_scan_key(source, trusted, singleton_names);
    // One check builds indexes over different file sets, which answer the
    // same question differently: a narrow one does not hold a module the
    // whole workspace has. Each set of answers keeps its own entry, or every
    // check would scan the files of all but the first index again.
    let mut free = None;
    for slot in 0..STORED_ANSWER_SETS {
        let entry = answer_set_key(&key, slot);
        let Some(stored) = cache.load(&entry) else {
            free = Some(entry);
            break;
        };
        if stored.source_len == source.len()
            && replays(&stored, &names_package, module_resolved, drop_in_verified)
        {
            return (stored.union, stored.singletons);
        }
    }
    let consistent = Cell::new(true);
    // Pure in the package list, so it cannot answer one root two ways.
    let package_questions = RefCell::new(BTreeMap::<String, bool>::new());
    let recording_package = |root: &str| {
        if let Some(answer) = package_questions.borrow().get(root) {
            return *answer;
        }
        let answer = names_package(root);
        package_questions
            .borrow_mut()
            .insert(root.to_owned(), answer);
        answer
    };
    let module_questions = RefCell::new(BTreeMap::<(usize, String), bool>::new());
    let drop_in_questions = RefCell::new(BTreeMap::<String, bool>::new());
    let recording_module = |line: usize, declaration: &str| {
        let answer = module_resolved(line, declaration);
        let mut questions = module_questions.borrow_mut();
        if *questions
            .entry((line, declaration.to_owned()))
            .or_insert(answer)
            != answer
        {
            consistent.set(false);
        }
        answer
    };
    let recording_drop_in = |krate: &str| {
        let answer = drop_in_verified(krate);
        let mut questions = drop_in_questions.borrow_mut();
        if *questions.entry(krate.to_owned()).or_insert(answer) != answer {
            consistent.set(false);
        }
        answer
    };
    let (union, singletons) = trusted_macro_binding_site_sets_asking(
        source,
        &recording_package,
        trusted,
        singleton_names,
        &recording_module,
        &recording_drop_in,
    );
    if let Some(entry) = free.filter(|_| consistent.get()) {
        let stored = PersistedMacroSiteScan {
            source_len: source.len(),
            package_questions: package_questions.into_inner().into_iter().collect(),
            module_questions: module_questions
                .into_inner()
                .into_iter()
                .map(|((line, declaration), answer)| (line, declaration, answer))
                .collect(),
            drop_in_questions: drop_in_questions.into_inner().into_iter().collect(),
            union: union.clone(),
            singletons: singletons.clone(),
        };
        // Best effort: a failed store only leaves the next run to rescan.
        let _ = cache.store_new(&entry, &stored);
    }
    (union, singletons)
}

/// [`trusted_macro_binding_sites`](crate::analysis::syntax::trusted_macro_binding_sites),
/// served from `cache` when a stored scan replays exactly. A file that cannot
/// bind any of `names` is answered without a cache read.
pub(in crate::analysis::classify) fn stored_macro_binding_sites(
    cache: Option<&RepoMacroSiteScanCache>,
    source: &str,
    packages: &BTreeSet<String>,
    names: &[&str],
    module_resolved: &dyn Fn(usize, &str) -> bool,
    drop_in_verified: &dyn Fn(&str) -> bool,
) -> Sites {
    if !crate::analysis::syntax::macro_binding_scan_needed(source, names) {
        return Sites::new();
    }
    trusted_macro_binding_site_sets_reused(
        cache,
        source,
        packages,
        names,
        &[],
        module_resolved,
        drop_in_verified,
    )
    .0
}

/// Whether every recorded question gets its recorded answer now.
fn replays(
    stored: &PersistedMacroSiteScan,
    names_package: &dyn Fn(&str) -> bool,
    module_resolved: &dyn Fn(usize, &str) -> bool,
    drop_in_verified: &dyn Fn(&str) -> bool,
) -> bool {
    stored
        .package_questions
        .iter()
        .all(|(root, answer)| names_package(root) == *answer)
        && stored
            .module_questions
            .iter()
            .all(|(line, declaration, answer)| module_resolved(*line, declaration) == *answer)
        && stored
            .drop_in_questions
            .iter()
            .all(|(krate, answer)| drop_in_verified(krate) == *answer)
}

#[cfg(test)]
mod tests;
