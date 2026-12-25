//! Cross-run reuse of one file's workspace macro-site scan (#11613).
//!
//! [`scan_macro_sites`](super::scan_macro_sites) asks
//! [`trusted_macro_binding_site_sets`] for each candidate file on every run.
//! That parse and walk is a pure function of the file text, the name inputs
//! and the answers of its two context callbacks. This wrapper records every
//! distinct callback question with its answer, stores the result once per
//! text and name inputs, and on a later run serves it only when every
//! recorded question still gets the recorded answer. A scan that asked the
//! same questions and got the same answers took the same path, so the served
//! sites are the ones a fresh scan returns; any changed answer rescans.
//!
//! A callback that answered one question two ways within one scan makes the
//! trace unreplayable, so nothing is stored for it.

use crate::analysis::seam_cache::{
    PersistedMacroSiteScan, RepoMacroSiteScanCache, macro_site_scan_key,
};
use crate::analysis::syntax::{MacroBindingSite, trusted_macro_binding_site_sets};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

type Sites = Vec<(String, MacroBindingSite)>;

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
    let package_names: Vec<&str> = packages.iter().map(String::as_str).collect();
    let key = macro_site_scan_key(source, &package_names, trusted, singleton_names);
    if let Some(stored) = cache.load(&key)
        && stored.source_len == source.len()
        && replays(&stored, module_resolved, drop_in_verified)
    {
        return (stored.union, stored.singletons);
    }
    let consistent = Cell::new(true);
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
    let (union, singletons) = trusted_macro_binding_site_sets(
        source,
        packages,
        trusted,
        singleton_names,
        &recording_module,
        &recording_drop_in,
    );
    if consistent.get() {
        let stored = PersistedMacroSiteScan {
            source_len: source.len(),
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
        let _ = cache.store_new(&key, &stored);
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
    module_resolved: &dyn Fn(usize, &str) -> bool,
    drop_in_verified: &dyn Fn(&str) -> bool,
) -> bool {
    stored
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
