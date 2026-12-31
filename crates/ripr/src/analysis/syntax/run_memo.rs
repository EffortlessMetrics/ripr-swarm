//! Run-scoped memo for pure per-source syntax products (#5363).
//!
//! One diff check builds several overlapping indexes (the changed packages'
//! admission index, the main index and each widened reach index), and every
//! consumer rescanned the same files: the external-docs scan, same-file
//! local test macro expansion and helper-oracle extraction each re-parse
//! source text that has not changed within the run. Each product is a pure
//! function of its source text, so it is stored under a digest of that text
//! for the lifetime of one scope and dropped when the scope ends.
//!
//! The memo is thread-local: a caller opts in on its own thread with
//! [`enter`]. The analysis thread enters one, and each parallel classification
//! worker holds its own for the whole pass (the Rust language analysis), so
//! workers memoize independently and never share entries. A thread without a
//! scope (tests, other analyses) computes every product directly, exactly as
//! before. Nothing outlives the outermost scope, so no product can be served
//! for content that changed between runs.

use sha2::{Digest, Sha256};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The pure syntax products a run memoizes. A product is part of the key so
/// two functions over the same text never share an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Product {
    ExternalDocs,
    LocalTestMacros,
    FunctionOracles,
    ForeignEntryImport,
    SourceNamings,
    ReachImportNames,
    CallMakingClosure,
    OwnerItemScan,
    ModuleScopes,
    ClosureArgumentPositions,
    InvokedCallbackParams,
    ReceiverLetBindings,
    MacroSites,
    DeclaredValueNames,
    IncludeDirectives,
    EmbedFileScan,
    StrippedFileImports,
    ItemSyntax,
    TypeNameBindings,
    FnCfgGates,
    LocalMacroCalls,
    CfgGatesOfFn,
    OwnerFoldPlan,
    OwnerBranchIndex,
    LocalAssertionPins,
    ModuleDeclarationGate,
    OwnerMatchArms,
    /// Whole-body `match` layout for arm selection (#20763).
    OwnerMatchLayout,
    ClosedOwnerRead,
    ExitRecordTypes,
    ScalarReturnExits,
    ReturnsLeaveTheFunction,
    ModuleStaticsByFn,
    /// The statements a `cfg` gates inside one function (#8629).
    CfgGatedStatements,
    /// Keyed by the names of the helper's nested functions (#8629).
    InertNestedFns,
    /// Whether a helper defers code past the await that runs it (#8629).
    HelperDefersCode,
    /// Keyed by the helper's name beside the test's text (#8629).
    AwaitedMentions,
    /// The parameters a helper may call as opaque values (#8629).
    OpaqueCallableParams,
    /// Keyed by the helper's called parameters (#8629).
    LendableNames,
    /// Keyed by the declaring file's directories beside its source (#20592).
    LibraryModulePaths,
    /// Whether source text may splice items the scan does not read (#22322).
    SourceMaySpliceItems,
    /// Not a syntax product: the workspace `cargo metadata` probe, keyed by
    /// the workspace root (#18102).
    CargoMetadataProbe,
}

impl Product {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::ExternalDocs => "external_docs",
            Self::LocalTestMacros => "local_test_macros",
            Self::FunctionOracles => "function_oracles",
            Self::ForeignEntryImport => "foreign_entry_import",
            Self::SourceNamings => "source_namings",
            Self::ReachImportNames => "reach_import_names",
            Self::CallMakingClosure => "call_making_closure",
            Self::OwnerItemScan => "owner_item_scan",
            Self::ModuleScopes => "module_scopes",
            Self::ClosureArgumentPositions => "closure_argument_positions",
            Self::InvokedCallbackParams => "invoked_callback_params",
            Self::ReceiverLetBindings => "receiver_let_bindings",
            Self::MacroSites => "macro_sites",
            Self::DeclaredValueNames => "declared_value_names",
            Self::IncludeDirectives => "include_directives",
            Self::EmbedFileScan => "embed_file_scan",
            Self::StrippedFileImports => "stripped_file_imports",
            Self::ItemSyntax => "item_syntax",
            Self::TypeNameBindings => "type_name_bindings",
            Self::FnCfgGates => "fn_cfg_gates",
            Self::LocalMacroCalls => "local_macro_calls",
            Self::CfgGatesOfFn => "cfg_gates_of_fn",
            Self::OwnerFoldPlan => "owner_fold_plan",
            Self::OwnerBranchIndex => "owner_branch_index",
            Self::LocalAssertionPins => "local_assertion_pins",
            Self::ModuleDeclarationGate => "module_declaration_gate",
            Self::OwnerMatchArms => "owner_match_arms",
            Self::OwnerMatchLayout => "owner_match_layout",
            Self::ClosedOwnerRead => "closed_owner_read",
            Self::ExitRecordTypes => "exit_record_types",
            Self::ScalarReturnExits => "scalar_return_exits",
            Self::ReturnsLeaveTheFunction => "returns_leave_the_function",
            Self::ModuleStaticsByFn => "module_statics_by_fn",
            Self::CfgGatedStatements => "cfg_gated_statements",
            Self::InertNestedFns => "inert_nested_fns",
            Self::HelperDefersCode => "helper_defers_code",
            Self::AwaitedMentions => "awaited_mentions",
            Self::OpaqueCallableParams => "opaque_callable_params",
            Self::LendableNames => "lendable_names",
            Self::LibraryModulePaths => "library_module_paths",
            Self::SourceMaySpliceItems => "source_may_splice_items",
            Self::CargoMetadataProbe => "cargo_metadata_probe",
        }
    }
}

type Key = (Product, [u8; 32]);

/// Scoped memo consultations by outcome (#9575). Measurement only: the
/// counters never feed a memo decision, so hit/miss behavior is identical
/// whether or not a caller reads them. Calls outside a scope consult no
/// entry and are not counted.
static MEMO_HITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static MEMO_MISSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Cumulative scoped hit/miss counts since process start. Callers that
/// measure one pass snapshot before and after and report the delta.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MemoStats {
    pub(crate) hits: u64,
    pub(crate) misses: u64,
}

impl MemoStats {
    /// Counts added since `earlier` (saturating, so a wrapped or foreign
    /// snapshot cannot underflow).
    pub(crate) fn since(self, earlier: MemoStats) -> MemoStats {
        MemoStats {
            hits: self.hits.saturating_sub(earlier.hits),
            misses: self.misses.saturating_sub(earlier.misses),
        }
    }
}

pub(crate) fn memo_stats() -> MemoStats {
    use std::sync::atomic::Ordering;
    MemoStats {
        hits: MEMO_HITS.load(Ordering::Relaxed),
        misses: MEMO_MISSES.load(Ordering::Relaxed),
    }
}

fn record_memo_outcome(hit: bool) {
    use std::sync::atomic::Ordering;
    if hit {
        MEMO_HITS.fetch_add(1, Ordering::Relaxed);
    } else {
        MEMO_MISSES.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Memo {
    depth: usize,
    entries: HashMap<Key, Rc<dyn Any>>,
}

thread_local! {
    static MEMO: RefCell<Memo> = RefCell::new(Memo::default());
}

/// Keeps the calling thread's memo alive. The outermost scope's drop clears
/// every entry; a nested scope shares the outer scope's entries.
#[must_use = "the memo is cleared when the scope is dropped"]
pub(crate) struct RunMemoScope(());

pub(crate) fn enter() -> RunMemoScope {
    MEMO.with(|memo| memo.borrow_mut().depth += 1);
    RunMemoScope(())
}

impl Drop for RunMemoScope {
    fn drop(&mut self) {
        MEMO.with(|memo| {
            let mut memo = memo.borrow_mut();
            memo.depth = memo.depth.saturating_sub(1);
            if memo.depth == 0 {
                memo.entries.clear();
            }
        });
    }
}

fn key(product: Product, discriminator: usize, extra: &str, source: &str) -> Key {
    let mut hasher = Sha256::new();
    hasher.update(discriminator.to_le_bytes());
    hasher.update(extra.len().to_le_bytes());
    hasher.update(extra.as_bytes());
    hasher.update(source.as_bytes());
    (product, hasher.finalize().into())
}

/// `compute`'s result for `(product, discriminator, source)`, computed once
/// per scope. Outside a scope it is computed on every call. `compute` runs
/// without the memo borrowed, so it may itself memoize other products.
///
/// Every call that consults an entry (a warm hit or a first computation)
/// records a memo read in the probe read trace, attributed to the caller.
#[track_caller]
pub(crate) fn memoize<T: Clone + 'static>(
    product: Product,
    discriminator: usize,
    source: &str,
    compute: impl FnOnce() -> T,
) -> T {
    memoize_with(product, discriminator, "", source, compute)
}

/// [`memoize`] for a product that also depends on `extra` (a name or other
/// query beside the source text): the entry is keyed by both.
#[track_caller]
pub(crate) fn memoize_with<T: Clone + 'static>(
    product: Product,
    discriminator: usize,
    extra: &str,
    source: &str,
    compute: impl FnOnce() -> T,
) -> T {
    if MEMO.with(|memo| memo.borrow().depth == 0) {
        return compute();
    }
    let key = key(product, discriminator, extra, source);
    crate::analysis::probe_read_trace::memo(product.name(), &key.1);
    let cached = MEMO.with(|memo| memo.borrow().entries.get(&key).cloned());
    if let Some(value) = cached.as_ref().and_then(|value| value.downcast_ref::<T>()) {
        record_memo_outcome(true);
        return value.clone();
    }
    record_memo_outcome(false);
    let value = compute();
    MEMO.with(|memo| {
        memo.borrow_mut()
            .entries
            .insert(key, Rc::new(value.clone()));
    });
    value
}

/// [`memoize`] for many sources at once, with the products the scope has not
/// yet seen computed on the rayon pool.
///
/// The results are exactly what `sources.iter().map(|s| memoize(product, 0,
/// s, || compute(s)))` returns, in order, and `compute` runs once per
/// distinct source that is not already in the scope. The memo itself is only
/// touched on the calling thread: workers run `compute` and nothing else, so
/// the thread-local scope still holds every product afterwards. A call from a
/// rayon worker, which must not block on a nested fan-out, computes in line.
///
/// `compute` runs on pool workers that have no scope of their own, so unlike
/// [`memoize`] it must not rely on memoizing other products: a nested
/// `memoize` there recomputes and nothing reaches the caller's scope. Keys use
/// discriminator 0 and no extra query, matching `memoize`. Each source records
/// one memo read on the calling thread, like the serial form.
#[track_caller]
pub(crate) fn memoize_many<T: Clone + Send + 'static>(
    product: Product,
    sources: &[&str],
    compute: impl Fn(&str) -> T + Sync,
) -> Vec<T> {
    let queries: Vec<MemoQuery<'_>> = sources
        .iter()
        .map(|source| MemoQuery {
            discriminator: 0,
            extra: "",
            source,
        })
        .collect();
    memoize_many_with(product, &queries, |query| compute(query.source))
}

/// One [`memoize_with`] consultation for [`memoize_many_with`]: the same
/// discriminator, extra query and source the serial call keys on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MemoQuery<'a> {
    pub(crate) discriminator: usize,
    pub(crate) extra: &'a str,
    pub(crate) source: &'a str,
}

/// Whether the calling thread holds a scope, so a product stored now is
/// served to a later [`memoize_with`] on this thread. A batch that only warms
/// the memo for a later serial fold checks this first: without a scope the
/// warmed products are dropped and the fold recomputes them.
pub(crate) fn active() -> bool {
    MEMO.with(|memo| memo.borrow().depth > 0)
}

/// [`memoize_many`] for queries that also carry a discriminator and an extra
/// query: each result is exactly what `memoize_with(product,
/// query.discriminator, query.extra, query.source, || compute(query))`
/// returns, in order, and `compute` runs once per distinct key the scope has
/// not yet stored, on the rayon pool unless the caller is a pool worker. The
/// same caveats as [`memoize_many`] apply: the memo is only touched on the
/// calling thread and `compute` runs without a scope.
#[track_caller]
pub(crate) fn memoize_many_with<T: Clone + Send + 'static>(
    product: Product,
    queries: &[MemoQuery<'_>],
    compute: impl Fn(&MemoQuery<'_>) -> T + Sync,
) -> Vec<T> {
    use rayon::prelude::*;
    let fan_out = rayon::current_thread_index().is_none();
    let run = |items: &[&MemoQuery<'_>]| -> Vec<T> {
        if fan_out {
            items.par_iter().map(|query| compute(query)).collect()
        } else {
            items.iter().map(|query| compute(query)).collect()
        }
    };
    if !active() {
        return run(&queries.iter().collect::<Vec<_>>());
    }
    let keys: Vec<Key> = queries
        .iter()
        .map(|query| key(product, query.discriminator, query.extra, query.source))
        .collect();
    for key in &keys {
        crate::analysis::probe_read_trace::memo(product.name(), &key.1);
    }
    let recall = |key: &Key| {
        MEMO.with(|memo| {
            memo.borrow()
                .entries
                .get(key)
                .and_then(|value| value.downcast_ref::<T>())
                .cloned()
        })
    };
    let mut seen = std::collections::HashSet::new();
    let missing: Vec<usize> = keys
        .iter()
        .enumerate()
        .filter(|(_, key)| recall(key).is_none() && seen.insert(**key))
        .map(|(position, _)| position)
        .collect();
    // Each distinct unseen key is one miss; every other consulted key —
    // already stored, or a repeat of a key this call is about to store —
    // is served from the scope and counts as a hit (#9575).
    for _ in 0..missing.len() {
        record_memo_outcome(false);
    }
    for _ in missing.len()..keys.len() {
        record_memo_outcome(true);
    }
    let missing_queries: Vec<&MemoQuery<'_>> =
        missing.iter().map(|position| &queries[*position]).collect();
    let computed = run(&missing_queries);
    MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        for (position, value) in missing.iter().zip(computed) {
            memo.entries.insert(keys[*position], Rc::new(value));
        }
    });
    // Every key is stored now; a query repeated in `queries` reads the one
    // product computed for its key, as the serial calls would.
    keys.iter()
        .zip(queries)
        .map(|(key, query)| recall(key).unwrap_or_else(|| compute(query)))
        .collect()
}

#[cfg(test)]
mod tests;
