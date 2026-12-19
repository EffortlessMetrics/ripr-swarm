//! Fact-layer cache for repo seam analysis (`cache/repo-seam-facts-v1`).
//!
//! Caches `Vec<ClassifiedSeam>` keyed on the aggregate workspace state
//! (per-file content hashes, cfg/features, config, test intent,
//! suppressions, analyzer version, schema version). The cold path
//! computes the inventory from scratch and writes the entry; the warm
//! path returns the cached entry when the key matches; corrupt entries
//! degrade to `Miss` so analysis never fails because of cache state.
//!
//! Per Campaign 5A acceptance:
//!
//! - cache fact layers only — `FileFacts`, owner index, `RepoSeam` facts,
//!   `TestGripEvidence`, `ClassifiedSeam` summaries. v1 caches the
//!   workspace-level `Vec<ClassifiedSeam>` (which transitively covers
//!   the listed layers) and per-file `FileFacts` so timed-out cold paths can
//!   still make the next run cheaper.
//! - never cache rendered JSON, Markdown, diagnostics, hover, or packet
//!   strings. The renderers re-render from the cached facts.
//! - codec stays behind a module boundary
//!   ([`codec::encode`] / [`codec::decode`]).
//! - never `bincode`. v1 uses `serde_json` (inspectable, easy to debug).
//!   `postcard` is the binary path if profiling later proves it
//!   necessary; the codec module is the only place that needs to change.
//!
//! The cache directory lives at:
//!
//! ```text
//! {workspace_root}/target/ripr/cache/repo-seam-facts/{schema_version}/{key_hash}.json
//! ```
//!
//! A companion corpus fingerprint cache
//! (`repo-corpus-fingerprint/{schema_version}/{fingerprint}.json`, issue
//! #2108) maps a stat-only corpus signature — sorted
//! `(path, mtime, size, ctime, device, inode)` tuples — to the aggregate
//! `files_content_hash` previously computed for that signature, so a warm
//! cache-key computation does not re-read the corpus. A fingerprint miss
//! costs nothing: the content hash is then computed exactly as before and
//! the mapping is stored. The signature is produced only where the inode
//! change time supplies a content-change witness, so on a platform without
//! one there is no signature and this cache is never consulted (issue
//! #3848).
//!
//! When `RIPR_CACHE_DIR` is set (non-empty), all cache writes and reads
//! use `{RIPR_CACHE_DIR}/...` as the cache base instead. When unset,
//! behaviour is unchanged — default `{workspace_root}/target/ripr/cache`.
//!
//! `{key_hash}` is the FNV-1a 64-bit hash of the canonical key fields,
//! so different keys land in different files and a v1 cache hit on a
//! v0.5 entry is impossible.

use super::cancellation;
use super::facts::FileFacts;
#[cfg(feature = "lang-python")]
use super::language::PythonFileFactStore;
#[cfg(feature = "lang-typescript")]
use super::language::TypeScriptFileFactStore;
use super::seam_classification::ClassifiedSeam;
#[cfg(test)]
use super::seam_classification::SeamGripClassCounts;
use super::seam_inventory::{SeamLimitSource, repo_exposure_seam_limit};
use super::syntax::RustModuleTreeScan;
use super::test_grip_evidence::RelatedTestGrip;
use super::test_grip_evidence::shared_grips::SharedGrips;
use crate::config::{
    PYTHON_PROJECT_MARKERS, PYTHON_SOURCE_DIR_MARKERS, TYPESCRIPT_PROJECT_MARKERS,
    TYPESCRIPT_SOURCE_DIR_MARKERS, detect_javascript_led_root, root_contains_detectable_python,
    source_dir_contains_detectable_python, source_dir_contains_detectable_typescript,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

// The producer's layer names are also the only names cache maintenance may
// inspect or remove. Defining both the typed names and inventory here makes a
// newly added producer layer visible to the CLI and xtask in the same change.
macro_rules! cache_layers {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy)]
        pub(crate) enum CacheLayer { $($variant),+ }

        impl CacheLayer {
            const fn name(self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }
        }

        /// Direct children of the cache root owned by ripr.
        pub const CACHE_LAYER_NAMES: &[&str] = &[$(CacheLayer::$variant.name()),+];
    };
}

cache_layers! {
    SeamFacts => "repo-seam-facts",
    SeamFactsSharded => "repo-seam-facts-sharded",
    CompactClassifiedSeams => "repo-compact-classified-seams",
    CompactClassifiedSeamsSharded => "repo-compact-classified-seams-sharded",
    CorpusFingerprint => "repo-corpus-fingerprint",
    FileFacts => "repo-file-facts",
    // TypeScript preview per-file facts (#10725): content-keyed envelopes the
    // diff-mode adapter reuses across runs, same conventions as FileFacts.
    TypeScriptFileFacts => "typescript-file-facts",
    // Python diff-mode per-file facts (#10914): the TypeScript store's
    // conventions, one content-keyed envelope per workspace file.
    PythonFileFacts => "python-file-facts",
    ModuleTreeScans => "repo-module-tree-scans",
    // Per-file workspace macro-site scans with their recorded context
    // questions (#11613): content-keyed, written once.
    MacroSiteScans => "repo-macro-site-scans",
    ScopedClassifiedSeams => "repo-scoped-classified-seams",
    // Test-only producer: `RepoSeamCountCache` is constructed only under
    // `#[cfg(test)]`. It stays registered so `cache clear` still removes
    // count caches left by earlier builds and test runs.
    SeamCounts => "repo-seam-counts",
}

#[derive(Clone, Copy)]
enum ClassifiedCacheFamily {
    SeamFacts,
    CompactClassifiedSeams,
}

impl ClassifiedCacheFamily {
    const fn layers(self) -> (CacheLayer, CacheLayer) {
        match self {
            Self::SeamFacts => (CacheLayer::SeamFacts, CacheLayer::SeamFactsSharded),
            Self::CompactClassifiedSeams => (
                CacheLayer::CompactClassifiedSeams,
                CacheLayer::CompactClassifiedSeamsSharded,
            ),
        }
    }
}

/// The product cache layer inventory, shared with cache maintenance in xtask.
pub fn cache_layer_names() -> &'static [&'static str] {
    CACHE_LAYER_NAMES
}

pub(crate) fn cache_layer_dir(workspace_root: &Path, layer: CacheLayer) -> PathBuf {
    cache_base_dir(workspace_root).join(layer.name())
}

/// A versioned entry directory under an already-resolved cache `base`,
/// for producers that shard their entries by a schema-version component.
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
pub(crate) fn cache_layer_versioned_dir(base: &Path, layer: CacheLayer, version: &str) -> PathBuf {
    base.join(layer.name()).join(version)
}

/// The directories production caches write entries into, under an already
/// resolved cache `base`, each with whether publishing there also creates
/// subdirectories (sharded generations do). `ripr doctor` probes these for
/// writability, so they must match each cache's `at` constructor; a test
/// pins that. The subdirectory flags come from each cache's own
/// `entry_dirs`/`entry_dir` (the impl that publishes there), never from a
/// second hand-written copy, so a store that starts creating
/// subdirectories moves doctor's probe with it (#6707).
pub(crate) fn production_entry_dirs(base: &Path) -> Vec<(PathBuf, bool)> {
    let mut dirs = Vec::new();
    dirs.extend(
        RepoSeamFactCache::at_base(base, ClassifiedCacheFamily::SeamFacts, CACHE_SCHEMA_VERSION)
            .entry_dirs(),
    );
    dirs.extend(
        RepoSeamFactCache::at_base(
            base,
            ClassifiedCacheFamily::CompactClassifiedSeams,
            COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION,
        )
        .entry_dirs(),
    );
    dirs.push(RepoCorpusFingerprintCache::at_base(base).entry_dir());
    dirs.push(RepoFileFactCache::at_base(base).entry_dir());
    #[cfg(feature = "lang-typescript")]
    dirs.push(TypeScriptFileFactStore::at_base(base).entry_dir());
    #[cfg(feature = "lang-python")]
    dirs.push(PythonFileFactStore::at_base(base).entry_dir());
    dirs.push(RepoModuleTreeScanCache::at_base(base).entry_dir());
    dirs.push(RepoMacroSiteScanCache::at_base(base).entry_dir());
    dirs.push(RepoScopedInventoryCache::at_base(base).entry_dir());
    dirs
}

/// Entries and bytes under `base` that this build never reads (#7047):
/// per-file fact entries written by other ripr builds or under older schema
/// versions, across the Rust, TypeScript and Python fact stores this build
/// knows. `ripr cache status` reports it; the next store prunes most of it.
pub(crate) fn file_fact_reclaimable(base: &Path) -> Reclaimable {
    #[cfg_attr(
        not(any(feature = "lang-python", feature = "lang-typescript")),
        expect(unused_mut, reason = "only preview-language stores add to the total")
    )]
    let mut total = RepoFileFactCache::at_base(base).reclaimable();
    #[cfg(feature = "lang-typescript")]
    total.add(TypeScriptFileFactStore::at_base(base).reclaimable());
    #[cfg(feature = "lang-python")]
    total.add(PythonFileFactStore::at_base(base).reclaimable());
    total
}

/// On-disk representation of seam-limit metadata embedded in the cache envelope.
/// Mirrors `SeamLimitInfo` but lives in the cache module to avoid a circular dep.
/// `#[serde(default)]` ensures old cache entries without this field deserialize
/// as `None` (= complete run; correct, since pre-Slice-B caches were full runs).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CachedSeamLimitInfo {
    pub(crate) analyzed: usize,
    pub(crate) total: usize,
    pub(crate) source: SeamLimitSource,
}

/// Cache schema version. Bump when the on-disk file shape changes; old
/// directories can be deleted on `cargo clean` or manually.
///
/// A change to extraction or classification alone takes no bump (#6852).
/// Every persisted entry is keyed on `build_identity::cache_identity()`
/// (#4564): the build commit, or the `build.rs` source digest for a dirty or
/// commit-less build, plus the compiled language features. A build whose
/// classification differs never reads entries another build wrote, whatever
/// this constant says. A bump for a semantic change only serializes
/// concurrent PRs on these lines and rewrites
/// `source_subject.corpus.cache_schema_version` in every honesty report.
/// The generations below that record semantic changes predate this rule.
///
/// `0.1` → `0.2`: `RelatedTestGrip` gained `relation_reason` and
/// `relation_confidence` fields in `analysis/related-test-precision-v1`.
/// Old envelopes lack those fields and would fail serde deserialization
/// of the new shape; the version bump routes new entries to a fresh
/// directory and lets old entries go orphaned (gc'd on `cargo clean`).
/// `0.3` → `0.4`: `RelatedTestGrip` gained producer-owned
/// `TestTargetEvidence`; old envelopes deserialize with a missing target and
/// would incorrectly turn valid indexed tests into static limitations.
/// `0.4` → `0.5`: error-variant discriminators changed from surrounding
/// expressions to producer-owned exact identities; old classified seams must
/// not be reused by full or compact consumers.
/// `0.6` → `0.7`: inline `#[cfg(test)]` source role (#3273) and
/// helper-evidence eligibility (#3286) changed classified-seam semantics
/// while the package version stayed `0.10.0`; old full classified entries
/// may carry pre-#3273 production roles and pre-#3286 relations and must
/// not be reused.
/// `0.7` -> `0.8`: Err-return guards now credit as assertion twins
/// (#3284) and repo-mode probe seeding filters evidence-role owners,
/// changing classified-seam content at package `0.10.0`.
/// `0.8` -> `0.9`: target evidence gained producer-owned workspace,
/// currentness, and package-identity authority (#3410).
/// `0.9` -> `1.0`: manifest-less package identity is derived per containing
/// directory rather than from the common root of all indexed files (#3410).
/// `1.0` -> `1.1`: a direct top-level `test` conjunct in
/// `cfg(all(...))` now carries evidence role regardless of conjunct order;
/// old classified seams may retain test-second helpers as production.
/// `1.1` -> `1.2`: nested `test` conjunctions in `cfg(all(...))` now carry
/// evidence role through the shared cfg-predicate authority (#3530); old
/// classified seams may retain nested-conjunct helpers as production.
/// `1.2` -> `1.3`: source roles now compose across include and module edges
/// (#3533); out-of-line `#[cfg(test)]` module helpers flip out of the
/// production inventory, changing classified-seam content.
/// `1.3` -> `1.4`: harness trial subjects gained helper-callback one-level
/// body evidence and method-position `unwrap`/`expect` smoke oracles
/// (#3603), and `custom_harness` registrations now validate against
/// parsed Cargo target metadata (#3608) — a misdeclared target keeps its
/// ordinary classification instead of receiving file-wide evidence role,
/// changing the production inventory classified seams derive from. Old
/// classified entries would serve evidence-blind classifications for
/// registered-harness workspaces.
/// `1.4` -> `1.5`: harness-target validation now sources workspace
/// membership and the test-target inventory from `cargo metadata`
/// itself (#3634), flipping verdicts for workspaces the manifest
/// emulation approximated (workspace-inherited path dependencies,
/// character-class member globs, wildcard exclude patterns). Old
/// classified entries would serve pre-#3634 grants for those
/// workspaces.
/// `1.5` -> `1.6`: the harness reachability authority (#3636) excludes
/// trial constructions that provably cannot reach the registered run
/// entry point's argument from the executable-test denominator and
/// discloses unresolved reachability, changing the test inventory
/// classified seams derive from for registered-harness workspaces. Old
/// classified entries would serve dead-construction over-credits.
/// `1.6` -> `1.7`: the guarded-Result-match review fixes (#3731) change
/// which guarded oracles exist and what their facts pin — the terminal
/// arm grammar, the first-comma `matches!` pattern slice, the bare-scrutinee
/// shadow gate, and the reveal-side variant/bare confirmation gates. Old
/// classified entries would serve conditional-failure over-credits and
/// stale guarded discrimination for warm workspaces.
/// `1.7` -> `1.8`: the #3731 review round-4 fixes change the guarded facts
/// and gates again — successful exits are not loud failures, a downcast
/// pin requires the cast's own observed result, the reveal-side owner
/// binding is defeated by a foreign same-name import, and repo-mode
/// discrimination requires scrutinee/owner callee identity. Old classified
/// entries would serve successful-exit over-credits and stale guarded
/// discrimination for warm workspaces.
/// `1.8` -> `1.9`: the #3731 review round-5 fixes change the guarded facts
/// and gates again — a guard equality pins only when its compared operand
/// is rooted at the arm's error binding, the first control transfer
/// decides arm termination, every Err arm's variant pin is collected, the
/// repo-mode scrutinee gate is bare-only, the foreign-import defeat scans
/// nested `use` declarations, and the own-crate gate admits the `[lib]`
/// target and hyphen-normalized names. Old classified entries would serve
/// unrelated-guard over-credits, stale pin lists, and stale guarded
/// discrimination for warm workspaces.
/// `1.9` -> `1.10`: the #3731 review round-6 fixes change the guarded
/// facts and gates again — a body pin counts only when it participates in
/// the arm's divergence decision, an if-form whose branches can return
/// successfully stops being terminal (and its pin stops crediting), and
/// the reveal-side owner binding is defeated by a same-named function in
/// the test's own package. Old classified entries would serve
/// dead-computation and escape-path over-credits for warm workspaces.
/// `1.10` -> `1.11`: the guarded facts gain the Ok-arm observation
/// decision (RIPR-SPEC-0175) and the reveal/repo confirmation gates
/// require it for success-payload return-value probes and seams — the
/// routing form and payload-ignoring Ok arms stop confirming. Old
/// classified entries would serve stale guarded discrimination for warm
/// workspaces.
/// `1.11` -> `1.12`: the parser-backed shadow facts (#3727 Slice A,
/// RIPR-SPEC-0175) switch the shadow authority behind the `SeamCalleeCall`
/// relation and the guarded-match oracle on the file's
/// `used_lexical_fallback` flag, changing which defeats and admits the
/// classification sees on parser-backed files. This cache loads BEFORE any
/// file-fact rebuild — a warm hit returns classified seams without
/// re-reading a single file — so the file-fact generation bump alone
/// cannot reach it: old classified entries would serve pre-#3727
/// shadow classification for warm workspaces indefinitely.
/// `1.12` -> `1.13`: match-arm pattern literals (#3766, EffortlessMetrics/ripr#1714)
/// exclude quoted comment text, so a sibling assertion observed only
/// through a pattern comment stops confirming the changed arm. Old
/// classified entries would serve comment-literal over-credits for warm
/// workspaces.
/// `1.13` -> `1.14`: a predicate boundary that names a same-file integer
/// `const` (`amount >= DISCOUNT_THRESHOLD`) now matches observed values
/// against the constant's value and accepts a test argument naming the
/// constant; an undeclared or ambiguous constant routes to the
/// unresolved-operand limitation. Old classified entries would keep
/// serving the unclosable `weakly_gripped` gap for warm workspaces.
/// `1.14` -> `1.15`: the Rust nesting budget refuses over-deep sources
/// before parsing, so those files move to lexical fallback with a typed
/// `rust_nesting_budget` reason. Old classified entries would serve
/// parser-backed classification for files the current parser path refuses.
/// 1.15 -> 1.16: typed semantic-body integrity (#4382); unsigned generations cold-recompute.
/// `1.16` -> `1.17`: a leading UTF-8 byte-order mark is dropped before
/// parsing and a non-UTF-8 source is indexed on lexical fallback instead of
/// aborting. Old classified entries would keep the ownerless line-1 findings
/// a BOM produced.
/// `1.17` -> `1.18`: full classified evidence may carry a producer-owned
/// Integration new-test proposal (#4576). A warm main `1.17` hit would hide
/// a now-admitted `Proposed` target.
/// `1.18` -> `1.19`: parser facts record each function's impl context
/// (#4558), which relates sibling-crate `Type::method()` calls. Old
/// classified entries would keep the refused relation.
/// `1.19` -> `1.20`: an `assert_eq!` that pins the owner's whole return
/// value through a call naming the owner confirms a changed `return_value`
/// expression (#4478), so return-value probes can move from
/// `weakly_exposed` to `exposed`. Old classified entries would keep serving
/// the unconfirmed discriminator for warm workspaces.
/// `1.21` was reserved by the unmerged owner-execution admission draft (#4478).
/// `1.22`: diagnostic-free oracle extraction and ErrorPath matching (#4748)
/// landed first. Preserve that generation rather than reusing it.
/// `1.22` -> `1.23`: shared parser-backed admission precedes bare assert_eq
/// return-value matching/observation (#4478). Deferred, uncollected, disabled
/// or ambiguously bound assertions cannot retain warm oracle credit.
/// `1.24`: ErrorPath/Predicate bare equality oracles share execution admission (#5027).
/// `1.25`: pairing consumes admitted equalities; nested-function/async-block returns
/// cannot suppress outer assertions (#5027 review). Both transitions are preserved
/// when combined with the later property-macro generations below.
/// `1.26`: quarantine unproven property-macro evidence after #4835.
/// Old favorable property-macro classifications and absent-limit results miss.
/// `1.27`: deny property-only call reach and opaque lexical-fallback tests;
/// reject known unrelated-package mentions after the published quarantine.
/// `1.29`: postmerge opaque-body oracle/reach refusal and ordinary generic
/// call preservation (#5131). `1.28` remains a separate integration proposal,
/// not an accepted generation owned by this candidate.
/// `1.30`: the body writes each distinct related test once in a table and
/// seams reference it by index; evidence is unchanged.
/// `1.31`: a seam with no related test reads reach `opaque`, not `no`, when
/// a transitive, macro or trait-dispatch path is unresolved (#5411).
/// `1.32`: weak grip requires established activation; a seam whose
/// activation is unknown classifies `activation_unknown`, not
/// `weakly_gripped` (#5946). Old entries would keep the weak-grip class.
/// `1.33`: `assert!(owner(..))` on a bool owner pins its whole result
/// (RIPR-SPEC-0197); predecessor weak predicate/return readings must miss.
/// `1.34`: combine those pins with lexical multiline and inline Trial
/// terminal-guard assertion twins (#5713). Both independent
/// `1.33` generations lack one transition and must miss this combination.
/// `1.35`: terminal guards retain balanced condition operands and later body
/// openers; quoted body bait cannot invent an assertion twin (#5713).
/// `1.36`: published intermediate matcher projection and failure guard facts.
/// `1.37`: unresolved failure macros grant no divergence authority; discarded
/// wrappers, Err block guards and weak wildcard operands retain ownership (#5713).
/// `1.33` -> `1.34`: a related test whose exact-value assertion statically
/// contradicts the owner's fold (#6026) keeps at most Weak oracle credit,
/// keeps the seam's gap open, and names the contradiction in the evidence
/// summary. Old classified entries would keep serving the wrong-valued
/// assertion's `strongly_gripped` closure for warm workspaces.
/// `1.38`: combine #5713 Err/block/wrapper ownership with landed #6701
/// contradiction handling and debug equality extraction. Either lineage
/// lacks part of the combined semantics and must miss.
/// `1.39`: landed #6633 changes match-arm confirmation beside an
/// owner-reaching test; combined classified entries must not replay
/// predecessor proximity-only confirmation after that semantic change.
/// `1.40`: probe shapes gain the parser-owned end byte (#5336); old fact
/// entries lack span geometry and must cold-recompute.
/// `1.41`: asserted-Err guarded matches (#6673), `ok_or(Variant)?` owner
/// propagation (#6695) and the sibling-variant reveal gate change oracle
/// facts, error-path witnesses and confirmations.
/// `1.42`: a boundary whose inputs ripr cannot read (unmapped or computed
/// operands, computed test or hop arguments, an opaque `CONST ± N`) reads
/// infection unknown instead of a missing discriminator (#6674, #6693,
/// #6672, #6671); old entries would replay the weak missing-input class.
/// `1.43`: inventory keeps one error_variant seam per error constructor;
/// the `return` around `Err(X)` and the payload call inside `Err(..)` are
/// twins and drop out (#6914).
/// `1.44`: a `return` around a method chain on an error constructor
/// (`return Err(X).context(..)`, #6935) and a call wrapping one
/// (`Poll::Ready(Err(X))`, #6938) are that constructor's twins too.
/// `1.45`: a test under a never-true cfg is no longer a test, so related
/// tests change (#6293). Old entries would keep crediting it.
/// `1.46`: `RepoSeam.owner_call` (#5357) carries the owner's call shape, and
/// path constants carry `ValueContext::Constant`. A warm `<= 1.45` hit would
/// serve every seam with an `Unknown` call shape and the old enum label.
/// `1.47`: an assertion in a `for` loop over a non-empty constant-row
/// table runs (#5328), so table-driven pins gain credit. Old entries would
/// keep refusing them.
/// `1.48`: a constant-row table's loop variable feeds one boundary input
/// per row (#5328), so table-driven boundary pins pair. Old entries would
/// keep the missing pairing.
/// `1.49`: tests generated by same-file `macro_rules!` invocations are
/// indexed and relate to what they call (#5334). Old entries would keep
/// their owners unreached, and each independent `1.33` lineage lacks the
/// other's transition.
/// `1.50`: activation credit follows the #6026 contradiction fold (#7007):
/// a related test whose exact-value assertion statically contradicts the
/// owner's fold no longer contributes call-site activation values or
/// boundary-equality coverage. Old classified entries would keep serving the
/// wrong test's observed value and the closed gap for warm workspaces.
/// `1.51`: evidence carries the producer-owned contradiction count over the
/// full related set (#7007 review). No serde default: a warm entry without
/// the field must miss rather than deserialize as a silent zero.
/// `1.52`: a call whose value is consumed emits no `call_presence` seam
/// (#6677). Old entries would keep those seams.
/// `1.53`: a whole-value literal naming a constructed field pins it
/// (RIPR-SPEC-0225), so field findings gain credit; a field read copied into
/// the expected literal stops clearing the missing field value. Old entries
/// would keep the previous verdicts.
/// `1.54`: an `assert_eq!` in a test-local check helper the test calls
/// eagerly is admitted as the test's own and pairs with a boundary input
/// passed through that call (#6482); old entries keep it uncredited.
/// `1.55`: seam IDs hash the line-ending-normalized logical offset (#7203);
/// a warm entry written from a CRLF working tree carries the
/// byte-spelling-shifted ID, so cross-checkout snapshot joins must
/// cold-recompute instead of replaying it.
/// `1.56`: a crate-root `tests/<name>.rs` / `tests/<name>/main.rs`
/// integration-target check helper's `assert_eq!` is credited like a
/// `#[cfg(test)]` helper (#7125). `src/tests/`, nested `tests/support/`,
/// and `examples/tests/` stay uncredited. Old entries keep those
/// findings under-credited.
/// `1.57`: the same helper is credited relative to the nearest owning
/// manifest, so a package nested under `tests/` (`tests/harness/tests/`)
/// is no longer under-credited. `tests/support/tests/` without that
/// manifest stays uncredited. Warm `1.56` entries keep the nested-member
/// under-credit.
/// `1.58`: nested-package autotest helpers additionally require Cargo
/// metadata membership, so a `[workspace] exclude` package cannot stay
/// `exposed` from a warm `1.57` hit (#7125).
/// `1.59`: a `harness = false` integration target cannot stay `exposed`
/// from a warm `1.58` hit (#7125).
/// `1.60`: a declared `[[test]]` with `test = false` cannot stay
/// `exposed` from a warm `1.59` hit (#7125).
/// `1.61`: a `tests/*.rs` Production helper without `assert_eq!` cannot
/// keep copied `assert!` / `.contains()` credit from a warm `1.60` hit
/// (#7125).
/// `1.62`: returned mutable-ledger partial witness and precise observer limit (#3215).
/// `1.63`: exact fallible literal-check receipt and dependency/config validity (#4478).
/// `1.64`: trait-dispatch reach for `Display`, `Debug`, comparison, `Hash`,
/// `Clone`, `Default`, `FromStr`, serde and `Arbitrary` impls needs that
/// trait's syntax in test-reached code, and a signature is no longer a call
/// to itself (#5577). Old entries would keep those seams `opaque`.
/// `1.65`: `#[tokio::test]` bodies admit owner-return pins read through one
/// `.await` on an async owner (#5040). Old entries would keep those
/// assertions refused as async tests.
/// `1.66`: `#[rstest]` case tables whose rows hold literals admit
/// owner-return pins. Old entries would keep those tests unidentified.
/// `1.67`: `#[rstest]` fixture parameters admit owner-return pins, with a
/// fixture receiver typed by its annotation (#6578). Old entries would keep
/// those tests refused.
/// `1.68`: identity-bound literal JSON construction admission (#7776).
/// `1.69`: inline expect-test comparisons pin owner returns, a `format!`
/// owner tail has a direct propagation witness, and an owner-body `expect!`
/// keeps its return paths open (#6578). Old entries keep those verdicts.
/// `1.68` is allocated to #7828's JSON admission, so neither change can
/// read a cache the other produced.
/// `1.70`: compose #7776 literal JSON with #6578 expect-test/format evidence.
/// `1.71`: a changed operand beside an unchanged closure in a returned tail
/// is neither conditional for the owner-return pin nor opaque for the
/// propagation witness (#6578). Old entries keep those seams unrevealed.
/// `1.72`: a colon inside a string or comment no longer mints a
/// `field_construction` probe (#6578). Old entries keep the spurious probe.
/// `1.73`: parser-owned match-head coverage lines (#5604), composing with
/// the already-landed string-colon boundary at `1.72`.
/// `1.74`: the guarded-match scan reads the RIPR-SPEC-0175 accepted-Err
/// form (one quiet `Err(Type::Variant) => {}` arm, every other arm loud).
/// Old entries keep those error-path seams unconfirmed.
/// `1.75`: a literal variant-field pattern on the owner's result pins the
/// changed field (#6578). Old entries keep the unconfirmed discriminator.
/// `1.76`: compose the variant-field pattern evidence with explicit-return
/// panic-assertion helper loans (#7818); neither standalone `1.75` is reusable.
/// `1.77`: a whole same-line comparison tail reaches its owner's return
/// (#8042). Old entries can keep a predicate's propagation unknown.
/// `1.78`: a verified `expect_file![..].assert_eq(..)` golden comparison
/// pins the owner's return (#6578). Old entries keep it a medium snapshot.
/// `1.79`: a changed early `return Err(Type::Variant { .. });` gets a
/// complete error-variant witness and an owner-return pin beside sibling
/// variant exits, and a payload-only change needs that whole-value pin
/// (#7063). Old entries keep those seams weakly exposed or variant-credited.
/// `1.80`: compose the golden-file pin, the early error-variant pins and
/// RIPR-SPEC-0225 decision 9's returned-array-element field credit (#7858);
/// no standalone `1.79` is reusable. Old entries keep that field's gap.
/// `1.81`: direct test-required helpers no longer seed production seams (#3213).
/// `1.82`: name unsupported parameter-field match selectors without changing proof (#8479).
/// `1.83`: canonical direct-record field match selection (#5500 / #5502).
/// `1.84`: check-helper argument pins (RIPR-SPEC-0197, RIPR-SPEC-0231 example 12).
/// `1.85`: a related test line at the call-fact budget withholds a seam's
/// absence claims under `rust_call_fact_budget` (#8600). Old entries can keep
/// an actionable gap beside a line that dropped a call.
/// `1.86`: the cache body carries each observed value's test file, which is
/// `serde(skip)` on the public `ValueFact` (#8948). Old entries load files as
/// absent and would render a bare `at line N` that a cold run does not.
/// `1.87`: default-root observers retain inline unit identity across owner
/// extraction, and inaccessible private-child calls lose direct evidence
/// (#4680). Old entries preserve the wrong target kind or oracle credit.
/// `1.88`: a `debug_assert_eq!` owner pin withholds the gap under
/// `rust_debug_assertion_profile_unresolved` (#8051). Old entries keep it.
/// `1.89`: a mockall `times(N)` on the one method a first-statement guard's
/// block calls, with test inputs on both sides of the edge, discriminates
/// the guard (RIPR-SPEC-0305). Old entries keep it weakly exposed.
/// `1.90`: an assertion in `tokio::spawn(async { .. })` joined by
/// `.await.unwrap()` or `.expect(..)` pins the owner (RIPR-SPEC-0197). Old
/// entries keep the async-block refusal.
/// `1.91`: a table loop that opens with `if SKIPPED.contains(&key) {
/// continue; }` over a literal `const` list lends the rows it lets through
/// to an arm selection (RIPR-SPEC-0229 decision 7). Old entries keep the
/// loop unread.
/// `1.92`: a match arm fed by a bounded caller loop inside an `Iterator::next`
/// and checked by a collect-and-compare test is withheld as
/// `rust_caller_loop_selector_unresolved` (RIPR-SPEC-0240, #5503). Old entries
/// keep the weak gap.
/// `1.93`: a write-only `Display::fmt` pinned by an exact `to_string()`
/// assertion is credited (RIPR-SPEC-0297, #9608). Old entries keep the weak gap.
/// `1.94`: a closure tail pinned on a helper-built receiver and a field of a
/// hand-written recording double are withheld as
/// `rust_framework_oracle_unresolved` (RIPR-SPEC-0240, #9609, #9610). Old
/// entries keep the weak gap.
/// `1.95`: a same-file assertion wrapper beside a proximity-only oracle names
/// `rust_macro_wrapped_assertion_unresolved` (RIPR-SPEC-0120, #7089). Old
/// entries keep the weak gap.
/// `1.96`: an exact pin on a closure tail, returned-receiver effect or
/// let-else exit withholds the gap under `rust_pinned_shape_unresolved`
/// (#9440). Old entries keep it weakly exposed.
/// `1.97`: effect-family assertions share execution admission (#8927). Old
/// entries credit an assertion that provably never runs.
/// `1.98`: safe typed function-pointer calls retain reach and can pin a
/// scalar owner return (RIPR-SPEC-0115/0197, #9478). Old entries lack the pin.
/// `1.99`: a one-line `else if` ladder tail flows its first arm to the
/// returned value (#9630). Old entries keep the unknown propagation.
/// `1.100`: arms that return the first arm's value leave the first condition
/// without a returned-value sink (#9843). Old entries keep the exposed verdict.
/// `1.101`: a same-file `macro_rules!` test table indexes one generated test
/// per row (#6925). Old entries read the table's owner as unreached.
/// `1.102`: the same equal-arm sink limit reads a rustfmt-layout branch
/// chain (#10134). Old entries keep the exposed verdict.
/// `1.103`: a `macro_rules!` test table whose generator is defined in another
/// file (`#[macro_use] mod`, or a parent module) indexes its tests (#6925).
/// Old entries read the table's owner as unreached.
/// `1.104`: a returned zero-initialized loop accumulator's update is a
/// `return_value` change credited by a literal non-empty nonzero pin
/// (RIPR-SPEC-0360, #6485). Old entries keep it `static_unknown`.
/// `1.105`: the generator may also be a `#[macro_export]` macro named by
/// `use crate::name;` (#10298). Old entries read the owner as unreached.
/// `1.106`: a returned loop accumulator pinned through a constant-row table
/// is credited by a row that walks a non-empty literal input and pins a
/// nonzero total; a table that separates nothing or cannot be read is
/// withheld (RIPR-SPEC-0360, #6485). Old entries read it as a gap.
/// `1.107`: a top-level `crate::name!` call to a `#[macro_export]` test
/// generator registers its tests like the imported ones (#10298).
/// `1.108`: a literal-row `#[test_case]` body counts as running once per row,
/// and an arrow-form `#[test_case(x => y)]` carries the named generated-
/// assertion limit (RIPR-SPEC-0120, #10190). Old entries read the test as
/// unidentified.
/// `1.109`: owners reached as a function value, generated by an item macro or
/// called inside `block_on` withhold the gap under
/// `rust_indirect_owner_call_unresolved`; `#[cfg_attr(<true>, test)]` is a
/// test (a `cfg_attr` that also adds `ignore` or `should_panic` is not, and a
/// separate `cfg_attr(ignore)` marks the test ignored); a comment after the
/// tail no longer defeats the owner pin (RIPR-SPEC-0240, #9442, #9443). The
/// cross-package wrapper reach limit of #10163, which landed at `1.102` without
/// its own bump, is invalidated by this generation too. Old entries keep the
/// weak reading.
/// `1.110`: a grouped `use crate::{a, b};` names each plain
/// `#[macro_export]` test generator member like a single import (#10298).
/// `1.111`: an `async` owner called through a test-local polling helper
/// (`block_on(owner(..))`) credits like `.await` (RIPR-SPEC-0197, #9478). Old
/// entries keep the indirect-owner limit.
/// `1.112`: a `=>` between the elements of a local `macro_rules!` test-table
/// row splits rows like `,`, `;` and `:` (#10298).
/// `1.113`: a clean `#[test_case(.. => literal)]` row credits as the
/// harness-compared return (RIPR-SPEC-0231 rule 9, #9619). Old entries keep
/// the row unread.
/// `1.114`: an update that adds a same-file function's value
/// (`t += double(*x).await * 1`) is a `return_value` change credited by a pin
/// whose run folds through that function (RIPR-SPEC-0360, #9478). Old entries
/// keep the update's `static_unknown` probe.
/// `1.115`: the row's inputs are substituted into the returned expression
/// (#10797); `1.114` credited a coincident row.
/// `1.116`: a `let` literal that a tuple, struct, `for` or other pattern
/// rebinds is not the owner call's argument (#10819); `1.115` paired it.
/// `1.117`: whole suffixed decimal integer arguments supply repository
/// activation and boundary equality values (#10839); older entries missed them.
/// `1.118`: a standard `Drop::drop` can be credited through a scope-end
/// carrier (RIPR-SPEC-0240, #10814).
/// `1.119`: a direct bare boolean assertion can grip its whole primitive
/// integer boundary after owner admission, consistency and exact-call pairing
/// (#8610). Old entries retain the missed weak repair result.
/// `1.120`: a literal-only integer expression that folds exactly adds its value
/// as an owner-scoped probe token, and the sole glob of the owner's declared
/// dependency reaches a `T::name(..)` owner (RIPR-SPEC-0158, RIPR-SPEC-0172,
/// #10479). Old entries keep the missed observation and the abstain.
/// `1.121`: a Display `write!` tail whose format template changed beyond
/// fixed text no longer borrows an exact output pin (#9836).
/// `1.122`: a pushed element embedding a type from outside the scanned workspace
/// no longer reads as comparing by its fields (#10684).
/// `1.123`: return/error matches! assertions require shared test execution
/// admission. Older entries may credit ignored or broad expected-panic tests.
/// `1.124`: retain the opaque assertion-macro limit beside nested expected
/// macros when a bare owner call sits outside their inputs (#9644). The same
/// version also covers a Kani proof harness getting its own source role
/// instead of reading as a production function (RIPR-SPEC-0367).
/// `1.125`: changed lines inside `verus! { .. }` seed one `static_unknown` probe
/// per region and side and name `verus_macro_region_unsupported`; verification
/// prelude globs (`vstd`, `creusot_std`, `prusti_contracts`) no longer refuse
/// assertion credit (RIPR-SPEC-0369, #11703).
/// `1.126`: a predicate on a self-closed `if` statement takes no branch-value
/// sink from the next line (#10880); `1.125` credited a coincident row.
/// `1.127`: those prelude globs keep assertion credit only when `Cargo.lock`
/// pins an audited version of the crate (RIPR-SPEC-0369). Old entries credited
/// by crate name alone.
/// `1.128`: a bare imported unit variant receiver resolves to its enum's impl, so
/// the receiver-unestablished withhold reads where a false gap was cached (#8782).
/// `1.129`: a repo predicate seam whose one-line `if` arms all hold the same
/// statement no longer reads propagated, so it cannot read strongly gripped
/// (#12053).
/// `1.131`: an `error_path` finding credits an exact pin of the variant a changed
/// arm removed when the owner call's input selects that arm (#12110).
/// `1.132`: a field write through a by-value receiver is no longer confirmed by
/// a read of the caller's unmoved binding (#12061).
/// `1.133`: a proximity-only or assertion-affinity test whose assertion pins
/// another function no longer lends a match-arm seam its propagation, activation
/// or discrimination credit (#12060).
/// `1.134`: a proximity test assertion that pins another function through a
/// local it reads no longer confirms the changed arm (#12056).
/// `1.135`: a changed match arm whose `match` value is consumed before the
/// owner returns it (method call, or a used `let`) is not confirmed (#12143).
/// `1.136`: an inline `<call>.unwrap_err()` / `.expect_err(..)` equality that
/// names the seam's variant is an `ExactErrorVariant` oracle, as the bound
/// spelling already was (#12266).
/// `1.137`: indirect-owner item scope decisions: item declarations and a known
/// different same-name item no longer read as owner-value uses (#10162).
/// `1.138`: an `Err(..)` constructor handed to a value-supplying adapter
/// (`or`, `and`, `ok_or`, `unwrap_or`, `map_err`, ..) no longer makes an
/// assertion an `ExactErrorVariant` oracle (#12359).
/// `1.139`: a table-test row title or template that merely quotes `eval`,
/// `with`, `this`, `arguments` or `Function` no longer hides the row's
/// mutation route; only code uses and computed keys do (#12253).
/// `1.140`: a verified `use claims::..` `assert_ok_eq!` / `assert_some_eq!` of a
/// literal pins an `Ok`/`Some` tail and reads `exact_value` / strong
/// (RIPR-SPEC-0197, RIPR-SPEC-0231 rule 10, #12304). Old entries keep `unknown`.
/// `1.141`: a comment inside a table-test callback no longer demotes the
/// row; the single-expect container check skips complete comments (#12494).
/// `1.142`: a doc example on an item gated by a default-on cargo feature
/// registers as a test again (#12230).
/// `1.143`: an assertion whose `Err(..)` constructor feeds a value-supplying
/// adapter is a relation, not an exact oracle of any kind (#12610).
/// `1.144`: a file-backed insta snapshot whose committed `.snap` file is
/// certainly missing no longer discriminates a seam, and the `.snap` listing is
/// part of the key (#12189).
/// `1.145`: a same-file assertion on another function lends a returned value
/// no oracle once a test that runs the owner is related (#12671).
/// `1.146`: a bare `assert_*snapshot!` counts as insta's only when no workspace
/// file defines a macro of that name (#12720).
/// `1.147`: a multi-line `assert_ok_eq!` / `assert_some_eq!` of a literal is
/// nominated like its one-line form and reads `exact_value` / strong under the
/// same owner-pin gates (RIPR-SPEC-0197, #12394). Old entries keep `unknown`.
/// `1.148`: an exact error-variant pin is no oracle on a returned-value seam it
/// cannot see (#12722).
/// `1.149`: a doc example registers as a test only when no gate on an enclosing
/// `mod`, `impl`, `trait` or `mod name;` declaration may leave it uncompiled (#12453).
/// `1.150`: a pinned literal that neither the owner before the diff nor after
/// it returns for the call's literal arguments is no exact-value pin, so it no
/// longer credits (#12716).
/// `1.151`: a test that invokes an assertion macro under a `use ..::assert_x as
/// name` rename names `rust_macro_wrapped_assertion_unresolved` instead of
/// reading as a gap (#12779). Old entries keep the gap.
/// `1.152`: an exact pin of a one-field integer tuple struct's `.0` (or through
/// a tuple-constructor receiver, under an imported std operator trait) now
/// credits the changed `T(e)` tail (#12796).
/// `1.153`: a bounded `.map(owner)` iterator chain with a resolved owner path and
/// matching literal `Vec` expectation credits through the owner-return pin (#9478).
/// `1.154`: a bare `assert_matches!` around an inherent owner call reads the
/// unplaced receiver withhold (#10666). Old entries keep the unnamed gap.
/// `1.155`: a macro-generated test borrows its invocation-site name scopes only
/// when its expansion declares nothing that could rebind a callee (#12320).
/// `1.156`: an exact error-variant pin on a returned-value seam it cannot see is
/// one fact in every view: the discriminate stage skips it like the related-test
/// record, which names it a different-arm pin and is not offered to imitate
/// (#12733, #12734).
/// `1.157`: the repo-wide audit credits a claims `assert_ok_eq!` / `assert_some_eq!`
/// statement through the same owner-pin decision as `ripr check` (#12394).
/// `1.158`: a bounded `.map(owner)` chain is credited at the first input where
/// the change is visible (#12841).
/// `1.159`: repo boundary evidence requires the boundary input and admitted
/// discriminating oracle in the same test (#7490).
/// `1.159`: proximity-only and unchanged-return-token oracles cannot discriminate (#12010).
/// `1.160`: compose #7490 boundary pairing with #12010 assertion-local sink identity
/// and return-delta confirmation; neither independent `1.159` is reusable.
/// `1.161`: external imported observers cannot inherit collection sink identity.
/// `1.159`: a cloned call-making callback cannot borrow an unrelated plain
/// helper assertion (#13219). Raw file facts are unchanged; helper credit is
/// recomputed after loading them.
/// `1.160`: same-named receiver and free calls no longer lend one another an
/// assertion oracle; real opposite-kind wrappers retain reach uncertainty (#12234).
/// `1.162`: compose successor 1.161 with main callback/call-kind semantics.
/// `1.163`: collection observers require importer-bound crate identities.
/// `1.161`: owner-bound field snapshots carry the shared framework limit
/// through full and compact evidence before recommendation admission (#13278).
/// Panic markers also use the producer-owned discrimination prefix (#13291).
/// `1.162`: computed local initializer operands do not become boundaries (#12981).
/// `1.163`: an exact error-variant pin that names a sibling variant of an
/// `error_variant` seam is graded weak in the related-test record, as the
/// discriminate stage already grades it (#12836).
/// `1.164`: a bare `assert_matches!` around a placed inherent owner call names
/// the unread-macro limitation instead of an unnamed gap (#12829).
/// `1.165`: a guarded `Result` match that names a sibling variant of an
/// `error_variant` seam is graded weak in the related-test record (#12897).
/// `1.166`: predicate-boundary facts carry the concrete drafted boundary
/// assertion (agent-efficiency study tweak #4). Old classified entries would
/// keep serving the placeholder template for warm workspaces.
/// `1.167`: a manifest-verified drop-in assertion import around an inherent
/// owner call names the unverifiable-macro limit when placement is
/// unavailable (#12886).
/// `1.168`: `MissingDiscriminatorFact` carries a typed `shape`; cached facts
/// written before the field cannot decode and inserted-guard facts name the
/// guard domain instead of the equality boundary (#12414).
/// `1.169`: the repo-wide audit withholds a plain `assert_eq!` whose literal the
/// current owner provably does not return; cached grips decided before the
/// withhold would keep crediting it (#13005).
/// `1.170`: an `Err(..)` constructor is credited only when every call between it
/// and its assertion macro is on the positive allowlist; wrapper and receiver
/// reads are refused (#12474).
/// `1.171`: a workspace assertion macro defined in another file that forwards
/// its operands to a std assertion names the macro-wrapped limit instead of an
/// unnamed gap, with nothing credited (#12886).
/// `1.172`: a receiver rebound by a multiline Python target withholds
/// protocol-entry credit (#9992).
/// `1.173`: `#[async_std::test]` bodies admit owner-return pins read through one
/// `.await` on an async owner (#5040). Old entries would keep those assertions
/// refused as async tests.
/// `1.174`: the repo-seam proximity gate reads a local's initializer, so an
/// assertion on a local bound to another function pins that function (#12264).
/// `1.175`: an equality whose compared error is replaced by an adapter such as
/// `map_err` classifies as a weak relational check, not an exact value; cached
/// grips decided before the refusal would keep crediting it (#12610).
/// `1.176`: a claims `assert_ok_eq!` / `assert_some_eq!` pins a whole-value
/// field of the struct the owner returns, and a whole-value field pin whose
/// field value neither owner version computes no longer credits (#12394,
/// #12864).
/// `1.177`: same multiline receiver binding refusal as `1.172` (#9992) — the
/// Python rule rejudges seams the `1.176` transition did not touch.
/// `1.178`: per-byte slice-counter boundary credit and repeat-array
/// (`&[x; n]`) input lengths in the shared `literal_slice_length` helper
/// (#5346, #12641) — cached boundary verdicts from before the widening are not
/// reused.
/// `1.180`: a constructed field or return spelled with a logical-or (`a || b`)
/// is no longer read as an opaque closure, so its direct propagation witness
/// can complete (#14326).
/// `1.181`: an exact assertion that pins only the success payload (`.unwrap()`,
/// `Ok(..)`, `Some(..)`) is no longer an oracle on a failure-arm (`Err` /
/// `None`) seam it cannot reach (#12757).
/// `1.182`: a module-level `const` read only by a same-module function gains a
/// reader entry, so cached verdicts for such a value would stay
/// `no_static_path` (#13592).
/// #14139 adds `RepoSeam::owner_opt_out` (serde-defaulted, absent unless the
/// owner carries `#[mutants::skip]`) without a bump: the attribute's bytes are
/// in `files_content_hash`, so adding or removing it changes the key, and the
/// key's analyzer build identity already keeps entries written by a build
/// without the field from this one. A bump would only rewrite
/// `source_subject.corpus.cache_schema_version` in every repo artifact.
/// `1.183`: the unresolved boundary-input activation summary leads with the
/// typed `activation_boundary_input_unresolved` token and the evidence record
/// no longer derives that category from the sentence (#14951), so a cached
/// summary without the token would lose its category.
/// `1.184`: a macro-generated test takes no invocation scopes when its file or
/// invocation scope rebinds an exempt std macro name (#12852).
/// `1.185`: an explicit registered harness uses only the selected Cargo target
/// key under an aliased workspace root (#15846).
/// `1.187`: a macro-generated test carrying an unrecognised attribute macro takes
/// no invocation scopes (#12857).
/// `1.189`: a std- or core-rooted import of an exempt macro name lets a
/// generated test keep its invocation scopes when the root is not shadowed (#12876).
/// `1.191`: a helper wrapper that reads `env!` or `option_env!` forwards
/// the helper result when neither name is rebound (#10357).
/// `1.192`: a `std::`/`core::` assertion whose root the manifest binds to a
/// package reads as an unknown oracle (#10150).
/// `1.193`: an assertion whose every owner call sits inside an untrusted inner
/// macro reads as an unknown oracle for that owner (#16188).
/// `1.194`: a `for` over any non-empty array runs its assertion, not only a
/// constant-row table (#14116).
/// `1.195`: an owner result bound to a local that only an untrusted inner macro
/// uses reads as an unknown oracle for that owner (#16192).
/// `1.196`: a check helper with `?` lends its assertion when every eager call
/// is `check(..)?` (#14116).
/// `1.197`: an owner result unwrapped or chained into a local that only an untrusted
/// inner macro uses reads as an unknown oracle for that owner (#16219).
/// `1.198`: an owner call whose result a statement discards (`let _ = pick(0);`,
/// `pick(0);`) is not a free observation beside a macro-held call (#16258).
/// `1.199`: a helper wrapper reading `include_str!` or `include_bytes!` forwards
/// its helper result unless either name is rebound (#10357).
/// `1.200`: a `matches!` or-pattern whose alternatives all pin a value reads
/// weak, not exact (#16286).
/// `1.201`: a renamed call in a test's own module file (`src/tests.rs`) reads
/// the enclosing module files, so a nested-block rename settles there too (#16277).
/// `1.202`: `assert_eq!(matches!(..), true)` reads only as strong as its
/// pattern (#16290).
/// `1.204`: a test whose every mention of the owner's name is bound by a
/// local of its body (`let dt = |x| x + 1;`, a nested `fn dt`) no longer
/// relates by `direct_owner_call` (#14552).
/// `1.205`: a boolean local compared with `true` reads as its
/// initializer (#16296).
/// `1.206`: a helper wrapper that logs through an audited
/// `tracing::`/`log::` leveled macro forwards (#10357).
/// `1.207`: a trait impl method on a receiver built by an indexed constructor
/// relates by `direct_owner_call` unless another method of the name may take
/// the call, and an inherent by-value twin withholds it (#15956, #15428).
/// `1.208`: a helper wrapper that builds a value through an
/// audited `anyhow::anyhow!` or `serde_json::json!` forwards (#10357).
/// `1.209`: a `&self` or `&mut self` trait impl method is name-only when a
/// standard trait's method of the name comes at an earlier probing step
/// (#16040).
/// `1.210`: a helper wrapper that calls `json!` imported by a
/// verified `use serde_json::json;` forwards (#10357).
/// `1.211`: a helper wrapper that calls `anyhow!` imported by a
/// verified `use anyhow::anyhow;` forwards (#10357).
/// `1.212`: a comma-less match block arm that only reads a helper
/// wrapper parameter no longer reads as rebinding it (#10357).
/// `1.213`: a helper whose every call to a name is qualified by its own type
/// parameter no longer credits the same-spelled module function (#12891).
/// `1.214`: a bare leveled logging macro behind a verified
/// `use tracing::info;` or `use log::warn;` is transparent (#16420).
/// `1.215`: an item macro naming `serde_json` refuses
/// bare `json!` forwarding credit (#16388).
/// `1.216`: source-bound failed property verification is an opaque repo limit,
/// with distinct typed failure outcomes in the provider identity (#10864).
/// `1.217`: a rootless grouped drop-in import is verified by its own
/// root, and body-scoped macro names join the scan only when invoked bare (#16388).
/// `1.218`: an owner's receiver kind is read from its parameter list after
/// the generics, including typed `self: &Self` receivers (#16352); the
/// history-sync branch independently used `1.218` for composing its import
/// (1.205) with protected swarm main (1.217) and public 352f9d796f (#16016).
/// `1.219`: the transparent rebinding scan reads every transparent
/// name as its standard macro unless an indexed file binds it (#16462).
/// `1.220`: a match arm whose selecting input no visible test passes reads
/// activation unknown instead of strongly gripped (#15359).
/// `1.222`: join both `1.218` meanings — the history-sync import composition
/// and receiver-kind reading after generics — with swarm main through
/// eb93827b32 (#16016); 1.220–1.221 are claimed by concurrent lanes.
/// `1.224`: expect-test fallback comparisons require their macro receiver (#7878).
/// `1.225`: repo-seam reach stages carry the producer-owned typed
/// `unresolved_reach_limit` through classified-seam cache round trips (#5492).
/// `1.226`:
/// a `src/bin/<name>.rs` file is a crate root for macro visibility (#10298).
/// `1.228`: repo field discrimination reuses the bounded whole-value field
/// pin beside legacy token matching (#7894).
/// `1.229`:
/// a target a manifest names with `path` is a crate root for macro
/// visibility (#10298); 1.227 is claimed in flight (#16466).
/// `1.229` (history-sync join): join the history-sync import composition
/// with protected swarm main through 21c9a79e6 (#16016); the import's own
/// `1.222` composition record and main's `1.220`/`1.224`/`1.225`/`1.226`/
/// `1.228` meanings are all retained.
/// `1.230` (history-sync join): the joined tree carried both `1.229` claims,
/// so it took a fresh number (#16016).
/// `1.230`: a path-qualified pin is read as unpinned and a peeled bool
/// payload is compared (#16400).
/// `1.231`: a bare owner parameter or `let`-bound local returned as the changed
/// tail reaches the return-value sink, and the matching owner-scoped name alone
/// no longer confirms observation (#13037).
/// `1.232` (history-sync join): the joined tree carried both `1.231` claims --
/// the import's fresh number and #13037's bare-name return tail (#16016).
/// `1.233`: import-path affinity for an owner inside an impl needs the test
/// line to name its type or trait (#16523); 1.232 is claimed in flight
/// (#16466).
/// `1.237`: a seam inside a match arm no related test input selects reads
/// activation unknown (#15401).
/// `1.238`: an `#[ignore]`d test selects no match arm (#16942).
/// `1.239`: a check helper's admitted literal selects its free-function arm
/// in repo seam grip (#16469).
/// `1.240`: the both-versions fold reads integer casts and record-parameter
/// fields, so an asserted input at which they agree withholds credit (#14840).
/// `1.241`: a seam takes only the match arm its column sits in, and the
/// emptiness arm reading skips `#[cfg(any())]` arms and reads nothing past
/// an unsettled `cfg` (#16945).
/// `1.243`: a test whose one owner call the shared arm reading reads as
/// selecting an enum-variant arm starts a match-arm repair (#11111); 1.242
/// is claimed in flight (#17103).
/// `1.248`: a changed binding returned as one tuple element is evaluated
/// against exact tuple pins (#17430); 1.244 to 1.247 are claimed in flight.
/// `1.253`: an exported assertion wrapper imported inside the inline test
/// module that calls it names the macro-wrapped limit (#12886); 1.249 to
/// 1.252 are claimed in flight.
/// History-sync join (#17352 successor): the joined tree keeps main's
/// `1.253`. The import's own `1.244` join number is retired; entries key on
/// the analyzer build identity (#4564), so the join needs no fresh number.
pub(crate) const CACHE_SCHEMA_VERSION: &str = "1.253";
/// `0.2` → `0.3`: same semantic transition as the outer cache (#3273 /
/// #3286) — sharded entries derive from the same facts and cannot bypass
/// the outer generation bump.
/// `0.3` → `0.4`: #3284 changes the facts sharded entries derive from
/// (guard oracle twins, evidence-role repo probe filtering).
/// `0.5` -> `0.6`: target package identity semantics changed with the outer
/// classified-seam cache.
/// `0.6` -> `0.7`: test-second `cfg(all(...))` helpers now carry evidence
/// role, changing the facts sharded entries derive from.
/// `0.7` -> `0.8`: nested `test` conjunctions in `cfg(all(...))` now carry
/// evidence role (#3530), changing the facts sharded entries derive from.
/// `0.8` -> `0.9`: source roles now compose across include and module edges
/// (#3533), changing the facts sharded entries derive from.
/// `0.9` -> `0.10`: #3603 trial evidence parity and #3608 harness-target
/// validation change the facts and production inventory the sharded
/// entries derive from.
/// `0.10` -> `0.11`: #3634 metadata-sourced harness validation flips
/// verdicts for workspaces the manifest emulation approximated.
/// `0.11` -> `0.12`: #3636 excludes unreachable harness trial
/// constructions from the executable-test denominator, changing the
/// facts sharded entries derive from.
/// `0.12` -> `0.13`: the guarded-Result-match review fixes (#3731) change
/// the oracle facts and confirmation gates sharded entries derive from —
/// same semantic transition as the outer classified-seam cache.
/// `0.13` -> `0.14`: the #3731 review round-4 fixes change the guarded
/// facts and gates again — same semantic transition as the outer
/// classified-seam cache.
/// `0.14` -> `0.15`: the #3731 review round-5 fixes change the guarded
/// facts and gates again — same semantic transition as the outer
/// classified-seam cache.
/// `0.15` -> `0.16`: the #3731 review round-6 fixes change the guarded
/// facts and gates again — same semantic transition as the outer
/// classified-seam cache.
/// `0.16` -> `0.17`: the guarded facts gain the Ok-arm observation
/// decision (RIPR-SPEC-0175) — same semantic transition as the outer
/// classified-seam cache.
/// `0.17` -> `0.18`: the parser-backed shadow facts (#3727 Slice A) change
/// which shadow defeats the classification sees — same semantic transition
/// as the outer classified-seam cache.
/// `0.18` -> `0.19`: match-arm pattern literals exclude quoted comment
/// text (#3766) — same semantic transition as the outer classified-seam
/// cache.
/// `0.19` -> `0.20`: named-constant boundary resolution — same semantic
/// transition as the outer classified-seam cache.
/// `0.20` -> `0.21`: Rust nesting budget refusal — same semantic
/// transition as the outer classified-seam cache.
/// 0.21 -> 0.22: typed semantic-body integrity (#4382); unsigned generations cold-recompute.
/// `0.22` -> `0.23`: BOM and non-UTF-8 Rust source decoding — same semantic
/// transition as the outer classified-seam cache.
/// `0.23` -> `0.24`: full classified evidence may carry a producer-owned
/// Integration new-test proposal (#4576) — same semantic transition as
/// the outer classified-seam cache. Compact evidence stays empty, so the
/// compact generation remains main's `0.24`.
/// `0.24` -> `0.25`: function impl context (#4558) — same semantic
/// transition as the outer classified-seam cache.
/// `0.25` -> `0.26`: owner-return pins (#4478) — same semantic transition
/// as the outer classified-seam cache.
/// `0.27` was reserved by the unmerged owner-execution admission draft.
/// `0.28`: diagnostic-free extraction/ErrorPath confirmation (#4748).
/// `0.28` -> `0.29`: shared return-oracle admission (#4478), same outer transition.
/// `0.30`/`0.31`: #5027 execution/pairing admission, preserved in this combination.
/// `0.32`: quarantine unresolved property macros.
/// `0.33`: property-only call/fallback admission and package-scoped mentions.
/// `0.35`: same postmerge opaque-boundary transition as full `1.29` (#5131).
/// `0.34` remains a separate, unaccepted integration proposal.
/// `0.36`: same related-test table body as full `1.30`.
/// `0.37`: same unresolved-reach transition as full `1.31` (#5411).
/// `0.38`: same weak-grip activation transition as full `1.32` (#5946).
/// `0.39`: same bool-owner pin transition as full `1.33`.
/// `0.40`: same combined terminal-guard transition as full `1.34` (#5713).
/// `0.41`: same balanced terminal-guard transition as full `1.35` (#5713).
/// `0.42`: published intermediate matcher/failure facts as full `1.36`.
/// `0.43`: same Err-only divergence authority as full `1.37`.
/// `0.39` -> `0.40`: same statically-contradicted exact-value assertion
/// transition as full `1.34` (#6026).
/// `0.44`: same combined #5713/#6701 transition as full `1.38`.
/// `0.45`: same #6633 match-arm confirmation transition as full `1.39`.
/// `0.46`: seams gain optional span geometry (#5336), same semantic
/// transition as full `1.40`.
/// `0.47`: same asserted-Err/`ok_or?` transition as full `1.41`.
/// `0.48`: same unresolved-boundary-input transition as full `1.42`.
/// `0.49`: same single error_variant transition as full `1.43`.
/// `0.50`: same wrapper twin transition as full `1.44`.
/// `0.51`: same never-true-cfg test transition as full `1.45` (#6293).
/// `0.52`: same owner call shape and constant label as full `1.46` (#5357).
/// `0.53`: same constant-row table transition as full `1.47` (#5328).
/// `0.54`: same table-row boundary input transition as full `1.48`.
/// `0.55`: same macro-generated test transition as full `1.49` (#5334).
/// `0.56`: same contradiction-activation transition as full `1.50` (#7007).
/// `0.57`: same producer-owned contradiction count as full `1.51`.
/// `0.58`: same consumed-call transition as full `1.52` (#6677).
/// `0.59`: same whole-value field transition as full `1.53` (RIPR-SPEC-0225).
/// `0.60`: same check-helper transition as full `1.54` (#6482).
/// `0.61`: same line-ending-normalized seam-ID transition as full `1.55`
/// (#7203); CRLF-checkout entries carry shifted IDs and must miss.
/// `0.62`: same integration-target check-helper transition as full `1.56`
/// (#7125).
/// `0.63`: same nested-member autotest-root transition as full `1.57`
/// (#7125).
/// `0.64`: same nested-package membership gate as full `1.58` (#7125).
/// `0.65`: same `harness = false` refusal as full `1.59` (#7125).
/// `0.66`: same `test = false` refusal as full `1.60` (#7125).
/// `0.67`: same `assert_eq!`-only Production helper gate as full `1.61`
/// (#7125).
/// `0.68`: same partial returned-ledger evidence as full `1.62`.
/// `0.69`: same literal-check receipt transition as full `1.63` (#4478).
/// `0.70`: same trait-dispatch scoping transition as full `1.64` (#5577).
/// `0.71`: same `#[tokio::test]` admission as full `1.65` (#5040).
/// `0.72`: same `#[rstest]` case-table admission as full `1.66`.
/// `0.73`: same `#[rstest]` fixture admission as full `1.67`.
/// `0.74`: same literal JSON admission as full `1.68`.
/// `0.75`: same expect-test and `format!` tail evidence as full `1.69`
/// (`0.74` is #7828's).
/// `0.76`: same composed evidence as full `1.70`.
/// `0.77`: same unchanged-closure tail evidence as full `1.71`.
/// `0.78`: same string-colon probe boundary as full `1.72`.
/// `0.79`: same composed match-head coverage as full `1.73` (#5604).
/// `0.80`: same accepted-Err guarded-match pins as full `1.74`.
/// `0.81`: same variant-field pattern evidence as full `1.75`.
/// `0.82`: same composed helper/pattern evidence as full `1.76`.
/// `0.83`: same returned-comparison transition as full `1.77` (#8042).
/// `0.84`: same golden-file pin evidence as full `1.78`.
/// `0.85`: same early error-variant pins as full `1.79` (#7063).
/// `0.86`: same composed golden-file, early error-variant and
/// returned-element field pins as full `1.80`.
/// `0.87`: direct test-required helper source roles (#3213).
/// `0.88`: same field-selector limitation metadata as full `1.82` (#8479).
/// `0.89`: same direct-record field selectors as full `1.83`.
/// `0.90`: same check-helper argument pins as full `1.84`.
/// `0.91`: same call-fact budget withholding as full `1.85` (#8600).
/// `0.92`: same cached observed-value test file as full `1.86` (#8948).
/// `0.93`: same module-motion target and private relation evidence as full `1.87`.
/// `0.94`: the cache body carries `statically_contradicted_related_tests`.
/// `0.95`: same `debug_` assertion limit as full `1.88` (#8051).
/// `0.96`: same mock call-count evidence as full `1.89`.
/// `0.97`: same spawned-task assertion pins as full `1.90`.
/// `0.98`: same skip-guarded table rows as full `1.91`.
/// `0.99`: same caller-loop selector limit as full `1.92`.
/// `0.100`: same Display string pin as full `1.93`.
/// `0.101`: same fixture-receiver and recording-double limits as full `1.94`.
/// `0.102`: same local-macro wrapper limit as full `1.95`.
/// `0.103`: same pinned-shape limit as full `1.96` (#9440).
/// `0.104`: same effect-assertion execution admission as full `1.97` (#8927).
/// `0.105`: same typed function-pointer pins as full `1.98` (#9478).
/// `0.106`: same one-line ladder tail as full `1.99`.
/// `0.107`: same equal-arm sink limit as full `1.100`.
/// `0.108`: same macro table tests as full `1.101`.
/// `0.109`: same multi-line equal-arm sink limit as full `1.102`.
/// `0.110`: same cross-file macro table tests as full `1.103`.
/// `0.111`: same loop-accumulator update as full `1.104` (#6485).
/// `0.112`: same exported-macro table tests as full `1.105`.
/// `0.113`: same table-driven loop-accumulator pin as full `1.106` (#6485).
/// `0.114`: same `crate::name!` generator registration as full `1.107` (#10298).
/// `0.115`: same `#[test_case]` row and generated-assertion limit as full
/// `1.108` (#10190).
/// `0.116`: same indirect-owner limit and `cfg_attr` test reading as full `1.109`.
/// `0.118`: same polling-helper owner pin as full `1.111` (#9478).
/// `0.119`: same arrow-row table splitting as full `1.112` (#10298).
/// `0.120`: same arrow-row oracle as full `1.113` (#9619).
/// `0.121`: same call-in-term accumulator as full `1.114` (#9478).
/// `0.122`: same row-input oracle as full `1.115` (#10797).
/// `0.123`: same rebound-let rule as full `1.116` (#10819).
/// `0.124`: same suffixed decimal argument values as full `1.117` (#10839).
/// `0.125`: same scope-end carrier as full `1.118` (#10814).
/// `0.126`: same boolean boundary grip as full `1.119` (#8610).
/// `0.127`: same literal fold and sole-glob reach as full `1.120` (#10479).
/// `0.128`: same Display placeholder-edit refusal as full `1.121` (#9836).
/// `0.130`: same matches! execution admission as full `1.123`.
/// `0.131`: same nested expected-macro limitation as full `1.124` (#9644).
/// `0.132`: same `verus!` region limit and prelude-glob credit as full `1.125`
/// (RIPR-SPEC-0369).
/// `0.133`: same self-closed `if` rule as full `1.126` (#10880).
/// `0.133`: same imported-variant receiver as full `1.127` (#8782).
/// `0.135`: same identical-arms propagation rule as full `1.129` (#12053).
/// `0.136`: same by-value receiver field-write rule as full `1.132` (#12061).
/// `0.137`: same proximity-pins-another-function rule as full `1.133` (#12060).
/// `0.138`: same inline `unwrap_err` variant pin as full `1.136` (#12266).
/// `0.139`: same indirect-owner item scope decisions as full `1.137` (#10162).
/// `0.140`: same adapter-fed `Err(..)` refusal as full `1.138` (#12359).
/// `0.141`: same table-row quoted-word rule as full `1.139` (#12253).
/// `0.142`: same claims payload-equality pin as full `1.140` (#12304).
/// `0.143`: same table-callback comment rule as full `1.141` (#12494).
/// `0.144`: same default-feature doctest rule as full `1.142` (#12230).
/// `0.145`: same adapter-fed `Err(..)` relation as full `1.143` (#12610).
/// `0.146`: same missing-committed-snapshot rule as full `1.144` (#12189).
/// `0.147`: same returned-value other-function refusal as full `1.145` (#12671).
/// `0.148`: same shadowed-snapshot-macro rule as full `1.146` (#12720).
/// `0.149`: same multi-line claims nomination as full `1.147` (#12394).
/// `0.150`: same error-pin refusal as full `1.148` (#12722).
/// `0.151`: same enclosing-cfg doctest rule as full `1.149` (#12453).
/// `0.152`: same neither-version literal refusal as full `1.150` (#12716).
/// `0.153`: same renamed-assertion-import limit as full `1.151` (#12779).
/// `0.154`: same tuple-projection pin as full `1.152` (#12796).
/// `0.155`: same path-value `.map(owner)` crediting as full `1.153` (#9478).
/// `0.156`: same unplaced `assert_matches!` withhold as full `1.154` (#10666).
/// `0.157`: same generated-test invocation-scope rule as full `1.155` (#12320).
/// `0.158`: same different-arm error-pin rule as full `1.156` (#12733, #12734).
/// `0.159`: same audit claims-payload crediting as full `1.157` (#12394).
/// `0.160`: same all-input `.map(owner)` visibility rule as full `1.158` (#12841).
/// `0.161`: same boundary-oracle pairing as full `1.159` (#7490).
/// `0.161`: same sink-identity and return-delta refusal as full `1.159` (#12010).
/// `0.162`: same combined #7490/#12010 semantics as full `1.160`.
/// `0.163`: same external-observer refusal as full `1.161`.
/// `0.161`: same cloned-callback withholding as full `1.159` (#13219).
/// `0.162`: same assertion call-kind refusal as full `1.160` (#12234).
/// `0.164`: composed successor and main semantics, matching full 1.162.
/// `0.165`: same importer-bound observer semantics as full 1.163.
/// `0.163`: same field-snapshot and panic marker authority as full `1.161`.
/// `0.164`: same computed-local boundary rule as full `1.162` (#12981).
/// `0.165`: same sibling-variant error-pin grade as full `1.163` (#12836).
/// `0.166`: same placed `assert_matches!` limit as full `1.164` (#12829).
/// `0.167`: same sibling-variant guarded-match grade as full `1.165` (#12897).
/// `0.168`: same drafted-boundary-assertion transition as full `1.166`.
/// `0.169`: same drop-in import limit as full `1.167` (#12886).
/// `0.170`: same typed missing-discriminator shape as full `1.168` (#12414).
/// `0.171`: same plain `assert_eq!` literal withhold as full `1.169` (#13005).
/// `0.172`: same positive Err-enclosing rule as full `1.170` (#12474).
/// `0.173`: same cross-file wrapper limit as full `1.171` (#12886).
/// `0.174`: same multiline receiver binding refusal as full `1.172` (#9992).
/// `0.175`: same `#[async_std::test]` admission as full `1.173` (#5040).
/// `0.176`: same local-bound proximity pin as full `1.174` (#12264).
/// `0.177`: same adapter-replaced error-read refusal as full `1.175` (#12610).
/// `0.178`: same claims field-construction pin as full `1.176` (#12394, #12864).
/// `0.179`: same multiline receiver binding refusal as full `1.177` (#9992).
/// `0.180`: same slice-counter boundary credit as full `1.178` (#5346, #12641).
/// `0.182`: same logical-or field witness as full `1.180` (#14326).
/// `0.183`: same failure-seam success-only refusal as full `1.181` (#12757).
/// `0.184`: same module-const reader entry as full `1.182` (#13592).
/// `0.185`: same typed boundary-input summary as full `1.183` (#14951).
/// `0.186`: same invocation-scope refusal as full `1.184` (#12852).
/// `0.187`: same explicit Cargo harness target identity as full `1.185` (#15846).
/// `0.189`: same attribute-macro scope refusal as full `1.187` (#12857).
/// `0.191`: same std-rooted import exemption as full `1.189` (#12876).
/// `0.193`: same env!-reading wrapper forwarding as full `1.191` (#10357).
/// `0.194`: same manifest-rebound assertion root as full `1.192` (#10150).
/// `0.195`: same macro-held owner call as full `1.193` (#16188).
/// `0.196`: same non-empty array loop execution as full `1.194` (#14116).
/// `0.197`: same macro-held owner-result local as full `1.195` (#16192).
/// `0.198`: same propagated fallible check helper as full `1.196` (#14116).
/// `0.199`: same chained owner-result local as full `1.197` (#16219).
/// `0.200`: same discarded owner call as full `1.198` (#16258).
/// `0.201`: same include-reading wrapper forwarding as full `1.199` (#10357).
/// `0.202`: same or-pattern oracle reading as full `1.200` (#16286).
/// `0.203`: same file-module nested-block rename as full `1.201` (#16277).
/// `0.204`: same compared-pattern oracle reading as full `1.202` (#16290).
/// `0.206`: same local-binder refusal as full `1.204` (#14552).
/// `0.207`: same compared-bool-local oracle reading as full `1.205` (#16296).
/// `0.208`: same audited logging-wrapper forwarding as full `1.206` (#10357).
/// `0.209`: same constructed trait receiver reading as full `1.207` (#15956).
/// `0.210`: same audited value-macro wrapper forwarding as full `1.208` (#10357).
/// `0.211`: same standard trait rival reading as full `1.209` (#16040).
/// `0.212`: same imported json! wrapper forwarding as full `1.210` (#10357).
/// `0.213`: same imported anyhow! wrapper forwarding as full `1.211` (#10357).
/// `0.214`: same block-arm parameter reading as full `1.212` (#10357).
/// `0.215`: same type-parameter-shadowed helper reading as full `1.213` (#12891).
/// `0.216`: same bare logging import route as full `1.214` (#16420).
/// `0.217`: same json item-macro refusal as full `1.215` (#16388).
/// `0.218`: same provider-failure limitation as full `1.216` (#10864).
/// `0.219`: same rootless-group and body-scope reading as full `1.217` (#16388).
/// `0.220`: same receiver kind reading after generics as full `1.218`
/// (#16352); the history-sync branch independently used `0.220` to match
/// its composed-import full `1.218` (#16016).
/// `0.221`: same transparent-context scan as full `1.219` (#16462).
/// `0.222`: same unselected match-arm activation reading as full `1.220`
/// (#15359).
/// `0.224`: match joined full `1.222` (#16016).
/// `0.226`: same expect-test fallback classification as full `1.224` (#7878).
/// `0.227`: same producer-owned reach `unresolved_reach_limit` as full `1.225` (#5492).
/// `0.228`: same binary-root macro visibility as full `1.226` (#10298).
/// `0.230`: same whole-value repo field discrimination as full `1.228` (#7894).
/// `0.231`: same manifest-named-root macro visibility as full `1.229` (#10298).
/// `0.231` (history-sync join): match joined full `1.229` (#16016).
/// `0.232` (history-sync join): the joined tree carried both `0.231` claims,
/// so it took a fresh number (#16016).
/// `0.232`: same path-qualified pin and peeled bool payload reading as full
/// `1.230` (#16400).
/// `0.233`: same bare-name return tail rule as full `1.231` (#13037).
/// `0.234` (history-sync join): same joined-tree rule as full `1.232` (#16016).
/// `0.235`: same type-qualified import-path affinity as full `1.233` (#16523).
/// `0.239`: same enclosing-arm activation reading as full `1.237` (#15401).
/// `0.240`: same ignored-test arm reading as full `1.238` (#16942).
/// `0.241`: same check-helper arm selection as full `1.239` (#16469).
/// `0.242`: same cast and record-field fold as full `1.240` (#14840).
/// `0.243`: same seam-column arm reading as full `1.241` (#16945).
/// `0.245`: same variant-arm repair start as full `1.243` (#11111).
/// `0.250`: same tuple-element return evaluation as full `1.248` (#17430).
/// `0.255`: same inline-module wrapper import as full `1.253` (#12886).
const SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION: &str = "0.255";

/// Compact-classified seam cache schema. This cache stores the same
/// `ClassifiedSeam` envelope shape as the full repo exposure cache, but
/// under a separate directory because the evidence payload is intentionally
/// compact and must never satisfy full repo-exposure consumers.
/// `0.3` → `0.4`: compact evidence derives from the same facts as the full
/// cache — the #3273 source-role and #3286 helper-evidence changes
/// invalidate prior compact entries at package `0.10.0`.
/// `0.4` → `0.5`: #3284 changes guard oracle facts and repo probe seeding.
/// `0.5` -> `0.6`: target evidence authority fields changed (#3410).
/// `0.6` -> `0.7`: manifest-less package identity semantics changed (#3410).
/// `0.7` -> `0.8`: test-second `cfg(all(...))` helpers now carry evidence
/// role, changing compact classified-seam content.
/// `0.8` -> `0.9`: nested `test` conjunctions in `cfg(all(...))` now carry
/// evidence role (#3530), changing compact classified-seam content.
/// `0.9` -> `0.10`: source roles now compose across include and module edges
/// (#3533); out-of-line `#[cfg(test)]` module helpers flip out of the
/// production inventory, changing compact classified-seam content.
/// `0.10` -> `0.11`: #3603 trial evidence parity and #3608 harness-target
/// validation change the facts and production inventory the compact
/// classified-seam entries derive from.
/// `0.11` -> `0.12`: #3634 metadata-sourced harness validation flips
/// verdicts for workspaces the manifest emulation approximated.
/// `0.12` -> `0.13`: #3636 excludes unreachable harness trial
/// constructions from the executable-test denominator, changing the
/// facts the compact classified-seam entries derive from.
/// `0.13` -> `0.14`: the guarded-Result-match review fixes (#3731) change
/// the oracle facts and confirmation gates the compact classified-seam
/// entries derive from — same semantic transition as the outer
/// classified-seam cache.
/// `0.14` -> `0.15`: the #3731 review round-4 fixes change the guarded
/// facts and gates again — same semantic transition as the outer
/// classified-seam cache.
/// `0.15` -> `0.16`: the #3731 review round-5 fixes change the guarded
/// facts and gates again — same semantic transition as the outer
/// classified-seam cache.
/// `0.16` -> `0.17`: the #3731 review round-6 fixes change the guarded
/// facts and gates again — same semantic transition as the outer
/// classified-seam cache.
/// `0.17` -> `0.18`: the guarded facts gain the Ok-arm observation
/// decision (RIPR-SPEC-0175) — same semantic transition as the outer
/// classified-seam cache.
/// `0.18` -> `0.19`: the parser-backed shadow facts (#3727 Slice A) change
/// which shadow defeats the classification sees — same semantic transition
/// as the outer classified-seam cache.
/// `0.19` -> `0.20`: match-arm pattern literals exclude quoted comment
/// text (#3766) — same semantic transition as the outer classified-seam
/// cache.
/// `0.20` -> `0.21`: named-constant boundary resolution — same semantic
/// transition as the outer classified-seam cache.
/// `0.21` -> `0.22`: Rust nesting budget refusal — same semantic
/// transition as the outer classified-seam cache.
/// 0.22 -> 0.23: typed semantic-body integrity (#4382); unsigned generations cold-recompute.
/// `0.23` -> `0.24`: BOM and non-UTF-8 Rust source decoding — same semantic
/// transition as the outer classified-seam cache.
/// `0.24` -> `0.25`: function impl context (#4558) — same semantic
/// transition as the outer classified-seam cache.
/// `0.25` -> `0.26`: owner-return pins (#4478) — same semantic transition
/// as the outer classified-seam cache.
/// `0.27` was reserved by the unmerged owner-execution admission draft.
/// `0.28`: diagnostic-free extraction/ErrorPath confirmation (#4748).
/// `0.28` -> `0.29`: shared return-oracle admission (#4478), same outer transition.
/// `0.30`/`0.31`: #5027 execution/pairing admission, preserved in this combination.
/// `0.32`: quarantine unresolved property macros.
/// `0.33`: property-only call/fallback admission and package-scoped mentions.
/// `0.35`: same postmerge opaque-boundary transition as full `1.29` (#5131).
/// `0.34` remains a separate, unaccepted integration proposal.
/// `0.36`: same related-test table body as full `1.30`.
/// `0.37`: same unresolved-reach transition as full `1.31` (#5411).
/// `0.38`: same weak-grip activation transition as full `1.32` (#5946).
/// `0.39`: same bool-owner pin transition as full `1.33`.
/// `0.40`: same combined terminal-guard transition as full `1.34` (#5713).
/// `0.41`: same balanced terminal-guard transition as full `1.35` (#5713).
/// `0.42`: published intermediate matcher/failure facts as full `1.36`.
/// `0.43`: same Err-only divergence authority as full `1.37`.
/// `0.39` -> `0.40`: same statically-contradicted exact-value assertion
/// transition as full `1.34` (#6026).
/// `0.44`: same combined #5713/#6701 transition as full `1.38`.
/// `0.45`: same #6633 match-arm confirmation transition as full `1.39`.
/// `0.46`: seams gain optional span geometry (#5336), same semantic
/// transition as full `1.40`.
/// `0.47`: same asserted-Err/`ok_or?` transition as full `1.41`.
/// `0.48`: same unresolved-boundary-input transition as full `1.42`.
/// `0.49`: same single error_variant transition as full `1.43`.
/// `0.50`: same wrapper twin transition as full `1.44`.
/// `0.51`: same never-true-cfg test transition as full `1.45` (#6293).
/// `0.52`: same owner call shape and constant label as full `1.46` (#5357).
/// `0.53`: same constant-row table transition as full `1.47` (#5328).
/// `0.54`: same table-row boundary input transition as full `1.48`.
/// `0.55`: same macro-generated test transition as full `1.49` (#5334).
/// `0.56`: same contradiction-activation transition as full `1.50` (#7007).
/// `0.57`: same producer-owned contradiction count as full `1.51`.
/// `0.58`: same consumed-call transition as full `1.52` (#6677).
/// `0.59`: same whole-value field transition as full `1.53` (RIPR-SPEC-0225).
/// `0.60`: same check-helper transition as full `1.54` (#6482).
/// `0.61`: same line-ending-normalized seam-ID transition as full `1.55`
/// (#7203); CRLF-checkout entries carry shifted IDs and must miss.
/// `0.62`: same integration-target check-helper transition as full `1.56`
/// (#7125).
/// `0.63`: same nested-member autotest-root transition as full `1.57`
/// (#7125).
/// `0.64`: same nested-package membership gate as full `1.58` (#7125).
/// `0.65`: same `harness = false` refusal as full `1.59` (#7125).
/// `0.66`: same `test = false` refusal as full `1.60` (#7125).
/// `0.67`: same `assert_eq!`-only Production helper gate as full `1.61`
/// (#7125).
/// `0.68`: same partial returned-ledger evidence as full `1.62`.
/// `0.69`: same literal-check receipt transition as full `1.63` (#4478).
/// `0.70`: same trait-dispatch scoping transition as full `1.64` (#5577).
/// `0.71`: same `#[tokio::test]` admission as full `1.65` (#5040).
/// `0.72`: same `#[rstest]` case-table admission as full `1.66`.
/// `0.73`: same `#[rstest]` fixture admission as full `1.67`.
/// `0.74`: same literal JSON admission as full `1.68`.
/// `0.75`: same expect-test and `format!` tail evidence as full `1.69`
/// (`0.74` is #7828's).
/// `0.76`: same composed evidence as full `1.70`.
/// `0.77`: same unchanged-closure tail evidence as full `1.71`.
/// `0.78`: same string-colon probe boundary as full `1.72`.
/// `0.79`: same composed match-head coverage as full `1.73` (#5604).
/// `0.80`: same accepted-Err guarded-match pins as full `1.74`.
/// `0.81`: same variant-field pattern evidence as full `1.75`.
/// `0.82`: same composed helper/pattern evidence as full `1.76`.
/// `0.83`: same returned-comparison transition as full `1.77` (#8042).
/// `0.84`: same golden-file pin evidence as full `1.78`.
/// `0.85`: same early error-variant pins as full `1.79` (#7063).
/// `0.86`: same composed golden-file, early error-variant and
/// returned-element field pins as full `1.80`.
/// `0.87`: direct test-required helper source roles (#3213).
/// `0.88`: same field-selector limitation metadata as full `1.82` (#8479).
/// `0.89`: same direct-record field selectors as full `1.83`.
/// `0.90`: same check-helper argument pins as full `1.84`.
/// `0.91`: same call-fact budget withholding as full `1.85` (#8600).
/// `0.92`: same cached observed-value test file as full `1.86` (#8948).
/// `0.93`: same module-motion target and private relation evidence as full `1.87`.
/// `0.94`: the cache body carries `statically_contradicted_related_tests`.
/// `0.95`: same `debug_` assertion limit as full `1.88` (#8051).
/// `0.96`: same mock call-count evidence as full `1.89`.
/// `0.97`: same spawned-task assertion pins as full `1.90`.
/// `0.98`: same skip-guarded table rows as full `1.91`.
/// `0.99`: same caller-loop selector limit as full `1.92`.
/// `0.100`: same Display string pin as full `1.93`.
/// `0.101`: same fixture-receiver and recording-double limits as full `1.94`.
/// `0.102`: same local-macro wrapper limit as full `1.95`.
/// `0.103`: same pinned-shape limit as full `1.96` (#9440).
/// `0.104`: same effect-assertion execution admission as full `1.97` (#8927).
/// `0.105`: same typed function-pointer pins as full `1.98` (#9478).
/// `0.106`: same one-line ladder tail as full `1.99`.
/// `0.107`: same equal-arm sink limit as full `1.100`.
/// `0.108`: same macro table tests as full `1.101`.
/// `0.109`: same multi-line equal-arm sink limit as full `1.102`.
/// `0.110`: same cross-file macro table tests as full `1.103`.
/// `0.111`: same loop-accumulator update as full `1.104` (#6485).
/// `0.112`: same exported-macro table tests as full `1.105`.
/// `0.113`: same table-driven loop-accumulator pin as full `1.106` (#6485).
/// `0.114`: same `crate::name!` generator registration as full `1.107` (#10298).
/// `0.115`: same `#[test_case]` row and generated-assertion limit as full
/// `1.108` (#10190).
/// `0.116`: same indirect-owner limit and `cfg_attr` test reading as full `1.109`.
/// `0.118`: same polling-helper owner pin as full `1.111` (#9478).
/// `0.119`: same arrow-row table splitting as full `1.112` (#10298).
/// `0.120`: same arrow-row oracle as full `1.113` (#9619).
/// `0.121`: same call-in-term accumulator as full `1.114` (#9478).
/// `0.122`: same row-input oracle as full `1.115` (#10797).
/// `0.123`: same rebound-let rule as full `1.116` (#10819).
/// `0.124`: same suffixed decimal argument values as full `1.117` (#10839).
/// `0.125`: same scope-end carrier as full `1.118` (#10814).
/// `0.126`: same boolean boundary grip as full `1.119` (#8610).
/// `0.127`: same literal fold and sole-glob reach as full `1.120` (#10479).
/// `0.128`: same Display placeholder-edit refusal as full `1.121` (#9836).
/// `0.130`: same matches! execution admission as full `1.123`.
/// `0.131`: same nested expected-macro limitation as full `1.124` (#9644).
/// `0.132`: same `verus!` region limit and prelude-glob credit as full `1.125`
/// (RIPR-SPEC-0369).
/// `0.133`: same self-closed `if` rule as full `1.126` (#10880).
/// `0.133`: same imported-variant receiver as full `1.127` (#8782).
/// `0.135`: same identical-arms propagation rule as full `1.129` (#12053).
/// `0.136`: same by-value receiver field-write rule as full `1.132` (#12061).
/// `0.137`: same proximity-pins-another-function rule as full `1.133` (#12060).
/// `0.138`: same inline `unwrap_err` variant pin as full `1.136` (#12266).
/// `0.139`: same indirect-owner item scope decisions as full `1.137` (#10162).
/// `0.140`: same adapter-fed `Err(..)` refusal as full `1.138` (#12359).
/// `0.141`: same table-row quoted-word rule as full `1.139` (#12253).
/// `0.142`: same claims payload-equality pin as full `1.140` (#12304).
/// `0.143`: same table-callback comment rule as full `1.141` (#12494).
/// `0.144`: same default-feature doctest rule as full `1.142` (#12230).
/// `0.145`: same adapter-fed `Err(..)` relation as full `1.143` (#12610).
/// `0.146`: same missing-committed-snapshot rule as full `1.144` (#12189).
/// `0.147`: same returned-value other-function refusal as full `1.145` (#12671).
/// `0.148`: same shadowed-snapshot-macro rule as full `1.146` (#12720).
/// `0.149`: same multi-line claims nomination as full `1.147` (#12394).
/// `0.150`: same error-pin refusal as full `1.148` (#12722).
/// `0.151`: same enclosing-cfg doctest rule as full `1.149` (#12453).
/// `0.152`: same neither-version literal refusal as full `1.150` (#12716).
/// `0.153`: same renamed-assertion-import limit as full `1.151` (#12779).
/// `0.154`: same tuple-projection pin as full `1.152` (#12796).
/// `0.155`: same path-value `.map(owner)` crediting as full `1.153` (#9478).
/// `0.156`: same unplaced `assert_matches!` withhold as full `1.154` (#10666).
/// `0.157`: same generated-test invocation-scope rule as full `1.155` (#12320).
/// `0.158`: same different-arm error-pin rule as full `1.156` (#12733, #12734).
/// `0.159`: same audit claims-payload crediting as full `1.157` (#12394).
/// `0.160`: same all-input `.map(owner)` visibility rule as full `1.158` (#12841).
/// `0.161`: same boundary-oracle pairing as full `1.159` (#7490).
/// `0.161`: same sink-identity and return-delta refusal as full `1.159` (#12010).
/// `0.162`: same combined #7490/#12010 semantics as full `1.160`.
/// `0.163`: same external-observer refusal as full `1.161`.
/// `0.161`: same cloned-callback withholding as full `1.159` (#13219).
/// `0.162`: same assertion call-kind refusal as full `1.160` (#12234).
/// `0.164`: composed successor and main semantics, matching full 1.162.
/// `0.165`: same importer-bound observer semantics as full 1.163.
/// `0.163`: same field-snapshot and panic marker authority as full `1.161`.
/// `0.164`: same computed-local boundary rule as full `1.162` (#12981).
/// `0.165`: same sibling-variant error-pin grade as full `1.163` (#12836).
/// `0.166`: same placed `assert_matches!` limit as full `1.164` (#12829).
/// `0.167`: same sibling-variant guarded-match grade as full `1.165` (#12897).
/// `0.168`: same drafted-boundary-assertion transition as full `1.166`.
/// `0.169`: same drop-in import limit as full `1.167` (#12886).
/// `0.170`: same typed missing-discriminator shape as full `1.168` (#12414).
/// `0.171`: same plain `assert_eq!` literal withhold as full `1.169` (#13005).
/// `0.172`: same positive Err-enclosing rule as full `1.170` (#12474).
/// `0.173`: same cross-file wrapper limit as full `1.171` (#12886).
/// `0.174`: same multiline receiver binding refusal as full `1.172` (#9992).
/// `0.175`: same `#[async_std::test]` admission as full `1.173` (#5040).
/// `0.176`: same local-bound proximity pin as full `1.174` (#12264).
/// `0.177`: same adapter-replaced error-read refusal as full `1.175` (#12610).
/// `0.178`: same claims field-construction pin as full `1.176` (#12394, #12864).
/// `0.179`: same multiline receiver binding refusal as full `1.177` (#9992).
/// `0.180`: same slice-counter boundary credit as full `1.178` (#5346, #12641).
/// `0.182`: same logical-or field witness as full `1.180` (#14326).
/// `0.183`: same failure-seam success-only refusal as full `1.181` (#12757).
/// `0.184`: same module-const reader entry as full `1.182` (#13592).
/// `0.185`: same typed boundary-input summary as full `1.183` (#14951).
/// `0.186`: same invocation-scope refusal as full `1.184` (#12852).
/// `0.187`: same explicit Cargo harness target identity as full `1.185` (#15846).
/// `0.189`: same attribute-macro scope refusal as full `1.187` (#12857).
/// `0.191`: same std-rooted import exemption as full `1.189` (#12876).
/// `0.193`: same env!-reading wrapper forwarding as full `1.191` (#10357).
/// `0.194`: same manifest-rebound assertion root as full `1.192` (#10150).
/// `0.195`: same macro-held owner call as full `1.193` (#16188).
/// `0.196`: same non-empty array loop execution as full `1.194` (#14116).
/// `0.197`: same macro-held owner-result local as full `1.195` (#16192).
/// `0.198`: same propagated fallible check helper as full `1.196` (#14116).
/// `0.199`: same chained owner-result local as full `1.197` (#16219).
/// `0.200`: same discarded owner call as full `1.198` (#16258).
/// `0.201`: same include-reading wrapper forwarding as full `1.199` (#10357).
/// `0.202`: same or-pattern oracle reading as full `1.200` (#16286).
/// `0.203`: same file-module nested-block rename as full `1.201` (#16277).
/// `0.204`: same compared-pattern oracle reading as full `1.202` (#16290).
/// `0.206`: same local-binder refusal as full `1.204` (#14552).
/// `0.207`: same compared-bool-local oracle reading as full `1.205` (#16296).
/// `0.208`: same audited logging-wrapper forwarding as full `1.206` (#10357).
/// `0.209`: same constructed trait receiver reading as full `1.207` (#15956).
/// `0.210`: same audited value-macro wrapper forwarding as full `1.208` (#10357).
/// `0.211`: same standard trait rival reading as full `1.209` (#16040).
/// `0.212`: same imported json! wrapper forwarding as full `1.210` (#10357).
/// `0.213`: same imported anyhow! wrapper forwarding as full `1.211` (#10357).
/// `0.214`: same block-arm parameter reading as full `1.212` (#10357).
/// `0.215`: same type-parameter-shadowed helper reading as full `1.213` (#12891).
/// `0.216`: same bare logging import route as full `1.214` (#16420).
/// `0.217`: same json item-macro refusal as full `1.215` (#16388).
/// `0.218`: same provider-failure limitation as full `1.216` (#10864).
/// `0.219`: same rootless-group and body-scope reading as full `1.217` (#16388).
/// `0.220`: same receiver kind reading after generics as full `1.218`
/// (#16352); the history-sync branch independently used `0.220` to match
/// its composed-import full `1.218` (#16016).
/// `0.221`: same transparent-context scan as full `1.219` (#16462).
/// `0.222`: same unselected match-arm activation reading as full `1.220`
/// (#15359).
/// `0.224`: match joined full `1.222` (#16016).
/// `0.226`: same expect-test fallback classification as full `1.224` (#7878).
/// `0.227`: same producer-owned reach `unresolved_reach_limit` as full `1.225` (#5492).
/// `0.228`: same binary-root macro visibility as full `1.226` (#10298).
/// `0.230`: same whole-value repo field discrimination as full `1.228` (#7894).
/// `0.231`: same manifest-named-root macro visibility as full `1.229` (#10298).
/// `0.231` (history-sync join): match joined full `1.229` (#16016).
/// `0.232` (history-sync join): the joined tree carried both `0.231` claims,
/// so it took a fresh number (#16016).
/// `0.232`: same path-qualified pin and peeled bool payload reading as full
/// `1.230` (#16400).
/// `0.233`: same bare-name return tail rule as full `1.231` (#13037).
/// `0.234` (history-sync join): same joined-tree rule as full `1.232` (#16016).
/// `0.235`: same type-qualified import-path affinity as full `1.233` (#16523).
/// `0.239`: same enclosing-arm activation reading as full `1.237` (#15401).
/// `0.240`: same ignored-test arm reading as full `1.238` (#16942).
/// `0.241`: same check-helper arm selection as full `1.239` (#16469).
/// `0.242`: same cast and record-field fold as full `1.240` (#14840).
/// `0.243`: same seam-column arm reading as full `1.241` (#16945).
/// `0.245`: same variant-arm repair start as full `1.243` (#11111).
/// `0.250`: same tuple-element return evaluation as full `1.248` (#17430).
/// `0.255`: same inline-module wrapper import as full `1.253` (#12886).
pub(crate) const COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION: &str = "0.255";

/// Compact class-count cache used by repo badge rendering. It keys off
/// the same workspace state as the full fact cache, but stores only
/// per-class counts so badge endpoints never need to deserialize the
/// multi-hundred-megabyte evidence cache.
/// `0.1` → `0.2`: class counts shifted with the #3273 source-role change
/// at package `0.10.0`; prior counts must not satisfy badge rendering.
/// Test-second source-role changes miss transitively because each count
/// entry key embeds the outer `CACHE_SCHEMA_VERSION`.
#[cfg(test)]
pub(crate) const COUNT_CACHE_SCHEMA_VERSION: &str = "0.2";

/// Per-file fact cache schema. This is intentionally separate from the
/// workspace-level classified seam cache so warm compute can reuse parser facts
/// even when a full classified seam entry has not been written yet.
/// `0.2` → `0.3`: `FunctionFact.is_test` widened from "has a test
/// attribute" to "has a test attribute or lives in an inline `#[cfg(test)]`
/// module" (#3273), and #3286 changed which of those functions the
/// helper-evidence graph admits — both while the package version stayed
/// `0.10.0`. Old per-file facts carry pre-#3273 role booleans and must
/// miss so the corrected producer repopulates them.
/// `0.3` -> `0.4`: TestFact assertions now include Err-return guards
/// (#3284); warm per-file facts from before the change would serve
/// guard-blind evidence at package `0.10.0`.
/// `0.4` -> `0.5`: `FunctionFact.is_test` now recognizes a direct
/// top-level `test` conjunct in `cfg(all(...))` regardless of order; old
/// file facts may retain test-second helpers as production.
/// `0.5` -> `0.6`: `FunctionFact.is_test` now recognizes nested `test`
/// conjunctions in `cfg(all(...))` through the shared cfg-predicate
/// authority (#3530); old file facts may retain nested-conjunct helpers as
/// production.
/// `0.6` -> `0.7`: `FunctionFact.is_test` is replaced by the typed
/// `FunctionFact.source_role` (#3531). The evidence-bit semantics are
/// unchanged, but the on-disk `FunctionFact` shape changed, so old
/// per-file entries cannot deserialize into the new model and must miss.
/// `0.7` -> `0.8`: `FileFacts` gained the module-declaration producer and
/// composed role provenance (#3533). Old entries predate the
/// `module_declarations` producer entirely: without the bump a warm hit
/// would serve composition-blind facts and silently disable composed
/// roles for that file.
/// `0.8` -> `0.9`: `cfg_attr`-introduced `#[path]` targets now classify as
/// a typed unknown (#3533 review). Entries from the `0.8` generation store
/// such declarations as `Default`, which would resolve the default file
/// Rust does not compile under the conditional configuration.
/// `0.9` -> `1.0`: call and literal extraction now masks comments (line
/// and nested block), string contents, and character literals before
/// scanning (#3633 review). Warm per-file facts from before the change
/// would serve comment-derived calls and numbers as live evidence.
/// `1.1` -> `1.2` through `1.2` -> `1.3`: the guarded-Result-match
/// grammar changed twice more within the same unreleased cycle (#3731
/// review): the terminal-arm grammar became a bounded depth-0 statement
/// grammar and the `matches!` pattern slice takes the first top-level
/// comma, so a warm pre-fix 1.2 hit would serve conditional-failure
/// matches and message-sliced pins as live oracle facts.
/// `1.3` -> `1.4`: the #3731 review round-4 fixes change which guarded
/// oracles exist and what their pins observe again — successful exits
/// (`return Ok(..)`, bare `return`, `exit(0)`) stop terminating arms, a
/// downcast pin now requires the cast's OWN result to be observed (with
/// `.expect(`/`.unwrap(` added as observers and ALL invocations
/// considered), so a warm pre-fix hit would serve successful-exit and
/// discarded/unobserved-downcast oracles as live facts.
/// `1.4` -> `1.5`: the #3731 review round-5 fixes change which guarded
/// oracles exist and what they pin again — a guard equality pins only when
/// its compared operand is rooted at the arm's error binding, the arm's
/// FIRST control transfer decides termination, and every Err arm's variant
/// pin joins the synthesized pin list — so a warm pre-fix hit would serve
/// unrelated-guard pins, successful-transfer arms, and single-pin texts as
/// live facts.
/// `1.5` -> `1.6`: the #3731 review round-6 fixes change which guarded
/// oracles exist and what they pin again — a body pin counts only when it
/// participates in the arm's divergence decision, an if-form whose
/// branches can return successfully stops being terminal, and each pin is
/// truncated individually while the joined pin list keeps its full length —
/// so a warm pre-fix hit would serve dead-computation pins, escape-path
/// arms, and overall-truncated pin lists as live facts.
/// `1.6` -> `1.7`: the guarded facts gain the Ok-arm observation decision
/// (RIPR-SPEC-0175): Ok-arm bodies are sliced at extraction and the fact
/// carries whether they observe the unwrapped success value, so a warm
/// pre-bump hit would serve routing-form and payload-ignoring facts
/// WITHOUT the decision — return-value confirmations would read the
/// missing decision as unobserved and silently under-credit (or, worse,
/// a future default flip would over-credit) — as live facts.
/// `1.7` -> `1.8`: the parser-backed shadow facts (#3727 Slice A,
/// RIPR-SPEC-0175): `FunctionFact`/`TestFact` gain `nested_fn_names` and
/// `let_bindings`, and both shadow consumers (the `SeamCalleeCall`
/// relation and the guarded-match scanner) switch their shadow authority
/// on `used_lexical_fallback` — a warm pre-bump hit would serve
/// parser-backed files WITHOUT the fact fields, and on those files the
/// flag law reads empty facts as real "no shadow", so the pre-extension
/// envelope could silently retire the lexical scanners' defeats.
///
/// Still no bump for #3603/#3608/#3636 themselves: per-file parser
/// facts are unchanged by the harness registry — it applies
/// registrations after the file-fact cache loads, re-validating every
/// build against the current manifests, and the #3636 reachability
/// authority runs inside that re-application — so a warm hit cannot
/// bypass either validation or reachability classification.
///
/// `1.8` -> `1.9`: the Rust nesting budget refuses over-deep sources before
/// parsing. A warm pre-bump hit would serve parser-backed facts for a file
/// the current parser path refuses, and the parse sites that re-read that
/// source would then disagree with the facts' `used_lexical_fallback` flag.
/// 1.9 -> 1.10: typed semantic-body integrity (#4382); unsigned generations cold-recompute.
///
/// `1.10` -> `1.11`: a leading UTF-8 byte-order mark is dropped before
/// parsing. A warm pre-bump hit for a BOM file would serve facts parsed with
/// the stray `U+FEFF`, where an item on line 1 has no owner.
///
/// `1.11` -> `1.12`: `FunctionFact.impl_attrs` (the enclosing `impl` block's
/// attributes). A warm pre-bump hit would deserialize it empty, so a
/// `#[pymethods]` method would silently lose its cross-language limitation.
/// `1.12` -> `1.13`: `FunctionFact.impl_context` (#4558). A warm pre-bump
/// hit would deserialize every function as `Unknown`, so a type-path call
/// could never relate until the file changed.
/// `1.13` -> `1.14`: `FunctionFact` gains the parser's item container
/// (`item`: free, local, inherent, trait impl or trait, with the `self`
/// receiver and body flags, #4478). A warm pre-bump hit would deserialize
/// every function as `Unknown`, silently retiring the owner-return pin on
/// parser-backed files.
/// `1.14` -> `1.15`: assertion diagnostics no longer manufacture error kinds
/// or unwrap-error-bound pins (#4748); old TestFact.assertions must not replay.
/// `1.16`: opaque property-macro mention facts replace invented functions,
/// tests and prop_assert oracles from #4835. Pre-quarantine facts cannot replay.
/// `1.17`: property assertion arguments are opaque calls; fallback cannot
/// fabricate property-body functions/tests. Published 1.16 facts must miss.
/// `1.18`: parser raw oracle scans exclude opaque property bodies (#5131).
/// Published `1.17` favorable discarded-oracle facts cannot replay.
/// `1.20`: unguarded wildcard pattern assertions are weak, not exact strong
/// oracles (#5397). Predecessor strong wildcard facts must not replay.
/// `1.21`: bodies and shape text are spans into the entry's `source`, not
/// allocated strings (#5415 step 2). Predecessor payloads carry bare-string
/// bodies that the span wire rejects, so they must cold-recompute.
/// The independent #5713 candidate used `1.21` for discarded matcher
/// refusal and `1.22` for consumed lexical multiline terminal guards.
/// `1.23`: combine the span wire with both #5713 transitions. Neither
/// predecessor family may replay favorable or guard-blind file facts.
/// `1.24`: balanced terminal-guard conditions and first-failure admission
/// replace truncated or quoted-body twins; guard-blind facts must miss.
/// `1.25`: published intermediate wrapped matcher and failure guard facts.
/// `1.26`: only whole Err returns establish failure guard twins (#5713).
/// `1.27`: landed #6701 recognizes debug equality operands in the shared
/// extractor. Duplicate debug equality now stores Weak/RelationalCheck
/// OracleFact values instead of Strong/ExactValue; warm raw facts must miss.
/// `1.22`: file-level `calls` are no longer stored (#5415 step 3); the
/// wire derives them from per-function calls, ignoring any legacy copy.
/// `1.28`: combine the #5713/#6701 oracle facts with landed #6820
/// derived file-call storage. Retained per-function calls are authoritative;
/// either predecessor family must rebuild this combined file-fact shape.
/// `1.29`: probe shapes gain the parser-owned end byte (#5336).
/// `1.30`: files that only parse as Rust 2021 (`gen` identifiers) are
/// parser-backed, and literal facts include char and byte literals (#5359).
/// Earlier lexical-fallback and literal facts must miss.
/// `1.31`: the guarded-match scan emits the #6673 asserted-Err form
/// (diverging Ok arm, exact assertion Err arm), and a `return`/tail
/// `x.ok_or(Type::Variant)?` line now produces an ErrorPath probe shape
/// (#6695); `1.30` facts lack both.
/// `1.32`: parser-backed facts carry the file's compact module item scopes,
/// so same-file helper crediting stops reparsing test files on warm runs
/// (#5363). `1.31` facts lack them.
/// `1.33`: parser-backed facts carry the trusted macro names a binding
/// site may report, so the trusted-macro scans skip parsing files that
/// cannot report a requested name (#5363). `1.32` facts lack them.
/// `1.34`: `call_deletion` shapes record whether the call's value is
/// consumed (#6677). Older facts would read every call as unconsumed.
/// `1.35`: binding candidates retain constructor name `json` (#7776).
/// `1.36`: parser-backed oracles include inline expect-test comparisons
/// (`expect![..].assert_eq(..)`, graded from the parsed shape), and
/// `expect` joins the trusted macro names a binding site may report
/// (#6578). `1.34` facts lack both; `1.35` is #7828's allocation.
/// `1.37`: compose JSON binding candidates with expect-test parser facts.
/// `1.38`: retain separate parser-owned match-head coverage (#5604).
/// `1.39`: the guarded-match scan emits the RIPR-SPEC-0175 accepted-Err
/// form; `1.38` facts lack it.
/// `1.40`: single-line `self.<field>` assignments mint a parser-owned
/// `field_construction` shape (RIPR-SPEC-0228, #6485). `1.39` facts lack it.
/// `1.41`: `expect_file` joins the trusted macro names a binding site may
/// report (#6578); `1.40` candidates never record it.
/// `1.42`: binding candidates include the names a macro definition's body
/// defines or imports (#5991). `1.41` candidates omit them.
/// `1.43`: direct test-required functions retain evidence-only roles (#3213).
/// `1.44`: binding candidates include a crate-root `extern crate x as std`
/// alias (#8388); `1.43` candidates omit it.
/// `1.45`: oracle facts drop statements that never run (RIPR-SPEC-0231
/// rule 8, #7638); `1.44` facts still credit them.
/// `1.46`: call facts retain safe typed function-pointer aliases (#9478).
/// `1.47`: `#[cfg_attr(<known-true>, test)]` marks a function as a test
/// (#9442); `1.46` facts leave it a production function.
/// `1.48`: a clean `#[test_case(.. => literal)]` row carries the
/// `assert_eq!` the harness runs (RIPR-SPEC-0231 rule 9, #9619); `1.47`
/// facts have no oracle for it.
/// `1.49`: an accumulator update with a call term is probed as
/// `return_value` (RIPR-SPEC-0360, #9478); `1.48` facts keep it unmapped.
/// `1.50`: the row's literal arguments are substituted into the returned
/// expression (#10797); `1.49` facts keep the unsubstituted row.
/// `1.51`: exact `#[kani::proof]` functions carry the proof-harness role
/// (RIPR-SPEC-0367); `1.50` facts leave them production.
/// `1.52`: an inline `unwrap_err` / `expect_err` equality against a named
/// variant is an `ExactErrorVariant` oracle fact (#12266); `1.51` facts keep
/// it `exact_value`.
/// `1.53`: an assertion whose `Err(..)` constructor feeds a value-supplying
/// adapter is no longer an `ExactErrorVariant` oracle fact (#12359); `1.52`
/// facts keep the old kind.
/// `1.54`: `assert_ok_eq` and `assert_some_eq` are trusted macro names, so the
/// stored binding candidates may name them (#12304); `1.53` facts cannot.
/// `1.55`: an assertion whose `Err(..)` constructor feeds a value-supplying
/// adapter is a weak relation, not an exact oracle fact of any kind (#12610).
/// `1.56`: bounded `.map(owner)` iterator chains emit synthetic owner call
/// facts for reach (#9478); `1.55` facts lack them.
/// `1.57`: `FileFacts` carry parsed `verus_guard_facts` (#10747); `1.56`
/// warm entries deserialize with an empty guard vector.
/// `1.58`: the positive Err-enclosing allowlist refuses wrapper and receiver
/// shapes that still read as `ExactErrorVariant` under the denylist (#12474).
/// `1.59`: file-fact keys carry the normalized path spelling (#13887); `1.58`
/// entries may name the same file under another spelling.
/// `1.60`: each branch value of an owner's tail `if`/`else` is probed as
/// `return_value` (#14385); `1.59` facts lack those probe shapes.
/// `1.61`: entries are framed as `<digest>\n<compact body>` and verified over
/// the stored body bytes (#9216); `1.60` entries embed the digest in the body
/// and need a re-serialization of every entry to verify, so they are not read.
/// `1.62`: probe shapes strictly inside a `#[test]` body (and no production
/// `fn`) are not stored (#13703); `1.61` entries still carry them.
/// `1.64`: `env` and `option_env` join the trusted macro names, so the
/// stored binding candidates may name them (#14116); `1.63` candidates
/// cannot, and would hide a `macro_rules! env` from the binding scan.
/// `1.63`: a unit owner's tail block of `;`-terminated statements is not
/// probed as `return_value` (#15459); `1.62` facts still carry that shape.
/// `1.65`: `include_bytes` and `include_str` join the trusted macro names
/// (#14116); `1.64` candidates cannot name them, and would hide a
/// `macro_rules! include_str` from the binding scan.
/// `1.66`: an item-position `include!` makes a file's binding candidates
/// `Any` (#16060); earlier candidates let the binding scan skip such a file.
/// `1.67`: a grouped `self` import that binds `serde_json` from another
/// path (`use other::serde_json::{self};`) is a `json` binding candidate
/// (#10357); earlier candidates let the binding scan skip such a file. The
/// bare crate name (`use serde_json::{self, json};`) is not (#16350).
/// `1.68`: candidates record `anyhow` imports and `anyhow` crate-namespace
/// rebindings (#10357); earlier candidates let the binding scan skip such a
/// file.
/// `1.69`: an item-position macro call whose tokens name `serde_json` is a
/// `json` binding candidate (#16388); earlier candidates let the binding
/// scan skip a file whose macro may alias the root.
/// `1.70`: unresolved property macro facts record `binding_only_identifiers`
/// (#10864); earlier entries read an empty set and keep over-withholding.
/// `1.71`: stored test assertions admit single-bracket and spaced expect-test
/// comparisons only with their parsed macro receiver, outside closures (#7878);
/// `1.70` facts keep the old snapshot oracle kinds.
/// `1.72`: the sole argument call of an `Err(..)` construction carries an
/// `error_path` probe shape whatever its type is named (#18664); `1.71` facts
/// give one only to payloads whose text contains `Error::`.
/// `1.73`: only [`macro_binding_candidates`] skips method-shaped `.expect(..)`
/// tokens; [`macro_binding_ambiguities`] keeps opaque `).expect(` captures
/// uncertain (#7901); `1.72` facts may carry the stale binding.
pub(crate) const FILE_FACT_CACHE_SCHEMA_VERSION: &str = "1.73";

/// Keep the best-effort classified-seam cache from turning a successful live
/// analysis into an unbounded post-analysis stall on large repos. Larger live
/// audits should surface a named cache-store limitation instead of spending the
/// remaining audit budget on full-evidence JSON serialization.
pub(crate) const CLASSIFIED_SEAM_CACHE_STORE_LIMIT: usize = 20_000;
pub(crate) const CLASSIFIED_SEAM_CACHE_STORE_LIMIT_ENV: &str = "RIPR_REPO_SEAM_CACHE_LIMIT";
pub(crate) const COMPACT_CLASSIFIED_SEAM_CACHE_STORE_LIMIT: usize = 100_000;
pub(crate) const COMPACT_CLASSIFIED_SEAM_CACHE_STORE_LIMIT_ENV: &str =
    "RIPR_COMPACT_REPO_SEAM_CACHE_MAX_SEAMS";
/// Ordinary encoded single-entry or shard ceiling. Named store-path bound for
/// #4999 / #3794; not a process-RSS guarantee and not a load/decode bound.
pub(crate) const CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_ENV: &str =
    "RIPR_CLASSIFIED_SEAM_CACHE_SHARD_BYTES";
/// Load ceiling for the single module-tree scan bundle (`scans.json`). The
/// bundle holds one small edge list per distinct source text, so a file
/// above this is corrupt, legacy, or hostile. Not a process-RSS guarantee.
pub(crate) const MODULE_TREE_SCAN_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const MODULE_TREE_SCAN_CACHE_MAX_BYTES_ENV: &str = "RIPR_MODULE_TREE_SCAN_CACHE_BYTES";
pub(crate) const CLASSIFIED_SEAM_CACHE_STORE_IO_BUFFER_BYTES: usize = 64 * 1024;
const CACHE_ENVELOPE_DIGEST_DOMAIN: &str = "ripr-cache:CacheEnvelope:v1";
const SHARDED_ENVELOPE_DIGEST_DOMAIN: &str = "ripr-cache:ShardedCacheEnvelope:v1";
const SHARDED_MANIFEST_DIGEST_DOMAIN: &str = "ripr-cache:ShardedCacheManifest:v1";

mod build_retention;
pub(crate) use build_retention::Reclaimable;
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
pub(crate) use build_retention::{
    BuildRetention, analyzer_version_from_entry_prefix, integer_schema_rank,
};
mod export;
mod macro_site_scans;
pub(crate) use macro_site_scans::{
    PersistedMacroSiteScan, RepoMacroSiteScanCache, macro_site_scan_key,
};
pub(crate) mod path_dependencies;
mod scoped_inventory;
#[cfg(test)]
mod semantic_identity_tests;
mod store;
pub(crate) use export::export_current;
#[cfg(test)]
pub(crate) use export::verify_current_export_for_test;
#[cfg(test)]
pub(crate) use scoped_inventory::SCOPED_INVENTORY_CACHE_SCHEMA_VERSION;
pub(crate) use scoped_inventory::{
    PersistedScopedInventory, PersistedSeamLimit, RepoScopedInventoryCache,
};

/// Environment variable that relocates the cache base directory. When set
/// to a non-empty path, all cache reads and writes use that path as the
/// root instead of `{workspace_root}/target/ripr/cache`. When unset or
/// empty the default `{workspace_root}/target/ripr/cache` is used.
///
/// This is useful for read-only or immutable source checkouts where
/// writing into `target/` is not permitted, and for redirecting the
/// cache to a faster or larger volume.
///
/// # Example
///
/// ```text
/// RIPR_CACHE_DIR=/var/cache/ripr ripr check --diff path/to/file.diff
/// ```
pub(crate) const CACHE_DIR_ENV: &str = "RIPR_CACHE_DIR";

/// Resolve the cache base directory.
///
/// When `RIPR_CACHE_DIR` is set to a non-empty value that base is used
/// directly (no sub-path is appended). When unset or empty the default
/// `{workspace_root}/target/ripr/cache` is returned, which is
/// byte-identical to the pre-relocation behaviour.
///
/// Takes the env-var value as a parameter rather than calling
/// `std::env::var` internally so tests can exercise both branches
/// without mutating process state.
pub(crate) fn cache_base_dir_from_env(
    workspace_root: &std::path::Path,
    env_value: Result<String, std::env::VarError>,
) -> PathBuf {
    match env_value {
        Ok(value) if !value.trim().is_empty() => PathBuf::from(value.trim()),
        _ => workspace_root.join("target").join("ripr").join("cache"),
    }
}

/// Resolve the cache base directory using the live process environment.
pub(crate) fn cache_base_dir(workspace_root: &std::path::Path) -> PathBuf {
    cache_base_dir_from_env(workspace_root, std::env::var(CACHE_DIR_ENV))
}

/// Read-only summary of a cache directory for status and diagnostics.
///
/// `entry_count` / `total_size_bytes` cover the entries `cache clear`
/// would remove (#5987); `foreign_entry_count` / `foreign_total_size_bytes`
/// cover files the same traversal found outside the recognized layers, so
/// status and clear describe the same owned set when they say "entries".
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CacheStatus {
    pub(crate) state: &'static str,
    pub(crate) total_size_bytes: u64,
    pub(crate) entry_count: usize,
    pub(crate) foreign_entry_count: usize,
    pub(crate) foreign_total_size_bytes: u64,
}

/// Inspect a cache directory without following symlinks or fabricating counts.
///
/// This is best-effort diagnostic output, not a security boundary or an atomic
/// snapshot. The standard-library path-based traversal has no portable
/// directory-handle-relative API, so a concurrent rename can still make a
/// reported total stale. Symlink entries are skipped and traversal failures
/// are surfaced as `partial`; callers must not use this report to authorize
/// access or make security decisions.
///
/// This is the per-layer inspector `cache clear` plans with: every regular
/// file under the inspected directory belongs to the layer being removed, so
/// nothing is reported as foreign (#5987).
pub(crate) fn inspect_cache_dir(cache_dir: &Path) -> CacheStatus {
    inspect_cache_dir_attributed(cache_dir, None)
}

/// Inspect a cache root, splitting the counts the way `cache clear` removes
/// (#5987): files under a recognized top-level layer in `CACHE_LAYER_NAMES`
/// are owned entries; every other file — foreign layers, stray notes, stale
/// schemas — is disclosed separately as foreign. Clear's preserve-siblings
/// design stays the authority; this report just stops counting files clear
/// will never remove as cache entries.
pub(crate) fn inspect_cache_root(cache_dir: &Path) -> CacheStatus {
    inspect_cache_dir_attributed(cache_dir, Some(CACHE_LAYER_NAMES))
}

fn inspect_cache_dir_attributed(
    cache_dir: &Path,
    owned_layer_names: Option<&[&str]>,
) -> CacheStatus {
    let metadata = match std::fs::symlink_metadata(cache_dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return CacheStatus {
                state: "not_found",
                total_size_bytes: 0,
                entry_count: 0,
                foreign_entry_count: 0,
                foreign_total_size_bytes: 0,
            };
        }
        Err(_) => {
            return CacheStatus {
                state: "unavailable",
                total_size_bytes: 0,
                entry_count: 0,
                foreign_entry_count: 0,
                foreign_total_size_bytes: 0,
            };
        }
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return CacheStatus {
            state: "unavailable",
            total_size_bytes: 0,
            entry_count: 0,
            foreign_entry_count: 0,
            foreign_total_size_bytes: 0,
        };
    }

    let mut total_size_bytes = 0u64;
    let mut entry_count = 0usize;
    let mut foreign_total_size_bytes = 0u64;
    let mut foreign_entry_count = 0usize;
    let mut partially_readable = false;
    // (directory, owned, is_top_level). `owned_layer_names == None` means the
    // per-layer/full inspection: every descendant is owned.
    let mut stack = vec![(cache_dir.to_path_buf(), true, true)];
    while let Some((dir, owned, is_top_level)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            partially_readable = true;
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                partially_readable = true;
                continue;
            };
            let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
                partially_readable = true;
                continue;
            };
            let file_type = metadata.file_type();
            if file_type.is_symlink() {
                continue;
            }
            let entry_name = entry.file_name();
            // Root-mode attribution must match what `cache clear` can remove
            // (#6777 review): only a recognized top-level DIRECTORY is an
            // owned layer, because the clear planner accepts named layers
            // only as directories and removes nothing otherwise. A regular
            // file wearing a layer name is foreign, not an owned entry.
            let child_owned = match owned_layer_names {
                Some(names) if is_top_level => {
                    file_type.is_dir() && names.iter().any(|name| entry_name == *name)
                }
                _ => owned,
            };
            if file_type.is_dir() {
                stack.push((entry.path(), child_owned, false));
            } else if file_type.is_file() {
                let (sizes, counts) = if child_owned {
                    (&mut total_size_bytes, &mut entry_count)
                } else {
                    (&mut foreign_total_size_bytes, &mut foreign_entry_count)
                };
                *sizes = sizes.saturating_add(metadata.len());
                *counts = counts.saturating_add(1);
            }
        }
    }

    CacheStatus {
        state: if partially_readable { "partial" } else { "ok" },
        total_size_bytes,
        entry_count,
        foreign_entry_count,
        foreign_total_size_bytes,
    }
}

pub(crate) fn classified_seam_cache_store_limit() -> Result<usize, String> {
    classified_seam_cache_store_limit_from_env(std::env::var(CLASSIFIED_SEAM_CACHE_STORE_LIMIT_ENV))
}

fn classified_seam_cache_store_limit_from_env(
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    seam_cache_store_limit_from_env(
        value,
        CLASSIFIED_SEAM_CACHE_STORE_LIMIT_ENV,
        CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
    )
}

// History-sync join: `seam_inventory::compact_prefill` still reads this limit
// in production, so it is not test-only here as it is on main (#19043).
pub(crate) fn compact_classified_seam_cache_store_limit() -> Result<usize, String> {
    compact_classified_seam_cache_store_limit_from_env(std::env::var(
        COMPACT_CLASSIFIED_SEAM_CACHE_STORE_LIMIT_ENV,
    ))
}

fn compact_classified_seam_cache_store_limit_from_env(
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    seam_cache_store_limit_from_env(
        value,
        COMPACT_CLASSIFIED_SEAM_CACHE_STORE_LIMIT_ENV,
        COMPACT_CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
    )
}

fn seam_cache_store_limit_from_env(
    value: Result<String, std::env::VarError>,
    env_name: &str,
    default_limit: usize,
) -> Result<usize, String> {
    match value {
        Ok(value) => parse_positive_seam_cache_store_limit(&value, env_name),
        Err(std::env::VarError::NotPresent) => Ok(default_limit),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!(
            "{env_name} must be valid UTF-8; set it to a whole number above zero, or unset it to use the default"
        )),
    }
}

fn parse_positive_seam_cache_store_limit(value: &str, env_name: &str) -> Result<usize, String> {
    let trimmed = value.trim();
    let parsed = trimmed
        .parse::<usize>()
        .map_err(|err| format!("{env_name} must be a positive integer: {err}; set it to a whole number above zero, or unset it to use the default"))?;
    if parsed == 0 {
        return Err(format!(
            "{env_name} must be a positive integer; set it to a whole number above zero, or unset it to use the default"
        ));
    }
    Ok(parsed)
}

pub(crate) fn module_tree_scan_cache_max_bytes() -> Result<usize, String> {
    seam_cache_store_limit_from_env(
        std::env::var(MODULE_TREE_SCAN_CACHE_MAX_BYTES_ENV),
        MODULE_TREE_SCAN_CACHE_MAX_BYTES_ENV,
        MODULE_TREE_SCAN_CACHE_MAX_BYTES,
    )
}

pub(crate) fn classified_seam_cache_encoded_shard_ceiling_bytes() -> Result<usize, String> {
    classified_seam_cache_encoded_shard_ceiling_from_env(std::env::var(
        CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_ENV,
    ))
}

fn classified_seam_cache_encoded_shard_ceiling_from_env(
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    seam_cache_store_limit_from_env(
        value,
        CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_ENV,
        CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES,
    )
}

/// Aggregate cache key — every field that, when changed, must invalidate
/// the workspace-level classified seam cache.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) struct RepoSeamCacheKey {
    pub(crate) schema_version: String,
    pub(crate) analyzer_version: String,
    pub(crate) workspace_root_hash: String,
    pub(crate) files_content_hash: String,
    pub(crate) cfg_features_hash: String,
    pub(crate) config_hash: String,
    pub(crate) test_intent_hash: String,
    pub(crate) suppressions_hash: String,
    pub(crate) workspace_manifests_hash: String,
    pub(crate) lockfile_hash: String,
    pub(crate) toolchain_hash: String,
    /// Encodes the effective seam limit: `"unlimited"` when the operator
    /// set `RIPR_REPO_EXPOSURE_SEAM_LIMIT=0` (unbounded opt-out), or
    /// `"limit_N"` for a positive built-in default, or `"limit_N_configured"`
    /// for an explicit `RIPR_REPO_EXPOSURE_SEAM_LIMIT`. Different limits produce
    /// different filenames, so a capped cache entry is never served for an
    /// unbounded run and vice-versa; the source is bound too, because a
    /// default cut may be widened for repair (`repair_widens_cut`) while an
    /// explicit cut of the same count never is (#1887).
    pub(crate) seam_limit_key: String,
}

impl RepoSeamCacheKey {
    /// Whether two keys describe the same workspace inputs. The effective
    /// seam limit is a run parameter, not a workspace input: a widened
    /// (repair) run publishes under a distinct limit identity for the very
    /// same workspace, so the limit identity is compared separately.
    pub(crate) fn same_workspace_inputs(&self, other: &Self) -> bool {
        self.schema_version == other.schema_version
            && self.analyzer_version == other.analyzer_version
            && self.workspace_root_hash == other.workspace_root_hash
            && self.files_content_hash == other.files_content_hash
            && self.cfg_features_hash == other.cfg_features_hash
            && self.config_hash == other.config_hash
            && self.test_intent_hash == other.test_intent_hash
            && self.suppressions_hash == other.suppressions_hash
            && self.workspace_manifests_hash == other.workspace_manifests_hash
            && self.lockfile_hash == other.lockfile_hash
            && self.toolchain_hash == other.toolchain_hash
    }

    /// Whether `published` is this key's own limit identity or the widened
    /// repair identity derived from it. A different base limit means the
    /// effective limit changed after the key was minted.
    pub(crate) fn limit_identity_matches(&self, published: &Self) -> bool {
        published.seam_limit_key == self.seam_limit_key
            || published
                .seam_limit_key
                .starts_with(&format!("{}_repair_", self.seam_limit_key))
    }
}

/// The cache-key segment for an effective seam limit. An explicit limit equal
/// to the built-in default must not share entries with it: the scoped
/// inventory stores a default cut within the repair ceiling as complete, and
/// replaying that verdict under an explicit cut would hide the operator's
/// limit (#1887). An invalid override (#4529) gets its own key.
pub(crate) fn seam_limit_key_for(
    limit: Result<Option<(usize, SeamLimitSource)>, String>,
) -> String {
    match limit {
        Ok(None) => "unlimited".to_string(),
        Ok(Some((n, SeamLimitSource::Default))) => format!("limit_{n}"),
        Ok(Some((n, SeamLimitSource::Configured))) => format!("limit_{n}_configured"),
        Err(_) => "invalid".to_string(),
    }
}

const CARGO_INPUT_IDENTITY_UNAVAILABLE: &str = "cargo_configuration_identity_unavailable";

/// Canonical spelling of a file-fact cache identity (#13887). Callers reach
/// the same file through native separators (discovery), forward slashes
/// (git/LSP), `./` prefixes, and on Windows through case variants and the
/// `\\?\` verbatim prefix; each spelling used to mint its own cache entry.
/// Mirrors the TypeScript fact store's `normalized_path`: forward slashes,
/// no leading `./`, no verbatim prefix, and case folding only where the
/// filesystem is case-insensitive.
fn normalize_file_fact_path(path: &Path) -> String {
    // Only Windows treats `\` as a separator (and folds case); on Unix a
    // backslash is an ordinary filename character, so rewriting it would
    // merge distinct files into one identity.
    #[cfg(windows)]
    let mut normalized = path.to_string_lossy().replace('\\', "/");
    #[cfg(not(windows))]
    let mut normalized = path.to_string_lossy().into_owned();
    while let Some(stripped) = normalized.strip_prefix("./") {
        normalized = stripped.to_string();
    }
    #[cfg(windows)]
    {
        if let Some(stripped) = normalized.strip_prefix("//?/UNC/") {
            normalized = format!("//{stripped}");
        } else if let Some(stripped) = normalized.strip_prefix("//?/") {
            normalized = stripped.to_string();
        }
        normalized = normalized.to_lowercase();
    }
    normalized
}

/// Identity of `path` as stored in a file-fact key. Non-UTF-8 paths keep
/// their verbatim spelling: the lossy form could merge two distinct files.
fn file_fact_identity_path(path: &Path) -> PathBuf {
    if path.to_str().is_some() {
        PathBuf::from(normalize_file_fact_path(path))
    } else {
        path.to_path_buf()
    }
}

/// Whether two spellings name the same file-fact identity.
fn file_fact_paths_equal(left: &Path, right: &Path) -> bool {
    if left.to_str().is_some() && right.to_str().is_some() {
        normalize_file_fact_path(left) == normalize_file_fact_path(right)
    } else {
        left == right
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RepoFileFactCacheKey {
    schema_version: String,
    analyzer_version: String,
    file_path: PathBuf,
    content_hash: String,
}

impl RepoFileFactCacheKey {
    pub(crate) fn new(file_path: &Path, content: &[u8]) -> Self {
        Self {
            schema_version: FILE_FACT_CACHE_SCHEMA_VERSION.to_string(),
            analyzer_version: crate::build_identity::cache_identity().to_string(),
            file_path: file_fact_identity_path(file_path),
            content_hash: hash_bytes(content),
        }
    }

    /// Workspace-relative path this key describes.
    pub(crate) fn file_path(&self) -> &Path {
        &self.file_path
    }

    /// Digest of the bytes this key was built from, in the per-file form
    /// [`FilesContentHashBuilder::push_digest`] folds (#4996).
    pub(crate) fn content_hash(&self) -> &str {
        &self.content_hash
    }

    /// Model a prior analyzer build without changing path, content or schema.
    #[cfg(test)]
    pub(crate) fn with_test_analyzer_identity(&self, analyzer_version: String) -> Self {
        Self {
            analyzer_version,
            ..self.clone()
        }
    }

    fn filename(&self) -> String {
        let file_path = normalize_file_fact_path(&self.file_path);
        let parts = [
            self.schema_version.as_str(),
            self.analyzer_version.as_str(),
            file_path.as_str(),
            self.content_hash.as_str(),
        ];
        let mut buf = String::new();
        for (idx, part) in parts.iter().enumerate() {
            if idx > 0 {
                buf.push('\0');
            }
            buf.push_str(part);
        }
        format!("{:016x}.json", fnv1a_64(buf.as_bytes()))
    }
}

impl RepoSeamCacheKey {
    /// Unknown Cargo configuration must never admit or publish classified
    /// evidence. Per-file parser facts remain independently reusable.
    pub(crate) fn is_reusable(&self) -> bool {
        !self
            .workspace_manifests_hash
            .ends_with(CARGO_INPUT_IDENTITY_UNAVAILABLE)
    }

    pub(crate) fn require_reusable(&self) -> Result<(), String> {
        if self.is_reusable() {
            Ok(())
        } else {
            Err(format!(
                "{CARGO_INPUT_IDENTITY_UNAVAILABLE}: restore readable regular Cargo/toolchain configuration within the 1 MiB per-file and 16 MiB total identity limits, and ensure Cargo home can be discovered, then retry"
            ))
        }
    }
    /// Filename component derived from the canonical key fields. The
    /// FNV-1a 64-bit hash is stable across releases (unlike
    /// `DefaultHasher`) and produces a 16-char lowercase hex string.
    /// `seam_limit_key` is included so capped runs and unbounded runs
    /// never share a cache file.
    pub(crate) fn filename(&self) -> String {
        let parts: [&str; 12] = [
            &self.schema_version,
            &self.analyzer_version,
            &self.workspace_root_hash,
            &self.files_content_hash,
            &self.cfg_features_hash,
            &self.config_hash,
            &self.test_intent_hash,
            &self.suppressions_hash,
            &self.workspace_manifests_hash,
            &self.lockfile_hash,
            &self.toolchain_hash,
            &self.seam_limit_key,
        ];
        let mut buf = String::new();
        for (i, p) in parts.iter().enumerate() {
            if i > 0 {
                buf.push('\0');
            }
            buf.push_str(p);
        }
        format!("{:016x}.json", fnv1a_64(buf.as_bytes()))
    }
}

/// Outcome of a cache load. `CorruptIgnored` exists so analysis can
/// continue when an entry is unreadable, malformed, or references a
/// schema we no longer accept.
#[derive(Debug)]
pub(crate) enum CacheLoad<T> {
    Hit(T),
    Miss,
    CorruptIgnored { reason: String },
}

type ClassifiedCacheLoad = CacheLoad<(
    Vec<ClassifiedSeam>,
    Option<CachedSeamLimitInfo>,
    Vec<PathBuf>,
)>;

#[cfg(test)]
type ClassifiedSeamsWithLimit = (Vec<ClassifiedSeam>, Option<CachedSeamLimitInfo>);

/// Bounded read of a classified-seam cache file (single entry, shard, or
/// manifest). The store never publishes a file above the encoded shard
/// ceiling, so a larger file on disk is corrupt, legacy, or hostile: the
/// bounded read fails instead of allocating it whole, and callers degrade
/// to `CorruptIgnored` rebuild. An unparseable ceiling env falls back to
/// the default ceiling rather than failing the load.
fn read_classified_cache_file(path: &Path) -> std::io::Result<Vec<u8>> {
    let ceiling = classified_seam_cache_encoded_shard_ceiling_bytes()
        .unwrap_or(CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES);
    let result = crate::bounded_input::read_with_limit(path, ceiling as u64);
    #[cfg(test)]
    tests::record_classified_load(|work| work.reads_finished += 1);
    result
}

/// Names the entry file in a corrupt-load reason so a burst of
/// "cache entry ignored" warnings is attributable (#4383).
fn corrupt_entry<T>(path: &Path, reason: impl std::fmt::Display) -> CacheLoad<T> {
    CacheLoad::CorruptIgnored {
        reason: format!("{}: {reason}", path.display()),
    }
}

/// Legacy test-only corpus snapshot (issue #4996 follow-up to #2108).
/// Production inventory no longer retains the raw source corpus; it folds
/// content identity incrementally through [`FilesContentHashBuilder`].
/// This snapshot stays — constructible without touching the filesystem —
/// as the byte-identical legacy oracle the streaming equivalence tests
/// compare against.
#[cfg(test)]
pub(crate) struct WorkspaceState<'a> {
    pub(crate) workspace_root: &'a Path,
    /// `(canonical relative path, content bytes)` for every Rust file
    /// the inventory will index — production **seam sources** plus test
    /// **evidence sources**. `ClassifiedSeam` carries `TestGripEvidence`
    /// derived from test files, so a test-only edit must invalidate the
    /// cache; restricting this to production files would let stale grip
    /// evidence survive a test rewrite. Order does not matter — the
    /// hash sorts before mixing.
    pub(crate) files: &'a [(PathBuf, Vec<u8>)],
    pub(crate) cfg_features: Option<&'a str>,
    pub(crate) config_text: Option<&'a str>,
    pub(crate) test_intent_text: Option<&'a str>,
    pub(crate) suppressions_text: Option<&'a str>,
}

/// Incremental aggregate content-hash builder (issue #4996). Fold one
/// file at a time in sorted-path order and release its bytes immediately;
/// `finish` returns the byte-identical value [`files_content_hash`]
/// computes for the same set, without ever retaining the whole corpus.
pub(crate) struct FilesContentHashBuilder {
    files_buf: String,
}

impl FilesContentHashBuilder {
    pub(crate) fn new() -> Self {
        Self {
            files_buf: String::new(),
        }
    }

    pub(crate) fn push(&mut self, path: &Path, content: &[u8]) {
        self.push_digest(path, &hash_bytes(content));
    }

    /// Fold a per-file digest already computed from the file's bytes, such
    /// as [`RepoFileFactCacheKey::content_hash`]. Same output as `push`.
    pub(crate) fn push_digest(&mut self, path: &Path, content_hash: &str) {
        self.files_buf
            .push_str(&path.to_string_lossy().replace('\\', "/"));
        self.files_buf.push('\0');
        self.files_buf.push_str(content_hash);
        self.files_buf.push('\n');
    }

    pub(crate) fn finish(self) -> String {
        hash_str(&self.files_buf)
    }
}

/// Aggregate content hash over the corpus file set — the exact derivation
/// production used before the #4996 streaming fold, kept as the
/// byte-identical legacy oracle for the streaming equivalence tests.
/// The corpus fingerprint fast path (issue #2108) rebuilds a byte-identical
/// cache key from a stored value instead of re-reading every file.
#[cfg(test)]
pub(crate) fn files_content_hash(files: &[(PathBuf, Vec<u8>)]) -> String {
    // Sort by path so file walk order does not change the hash.
    let mut sorted_files: Vec<(&PathBuf, &Vec<u8>)> = files.iter().map(|(p, b)| (p, b)).collect();
    sorted_files.sort_by(|a, b| a.0.cmp(b.0));
    let mut builder = FilesContentHashBuilder::new();
    for (path, content) in sorted_files {
        builder.push(path, content);
    }
    builder.finish()
}

/// Cache-key inputs other than the corpus content hash. The fingerprint
/// fast path (issue #2108) holds no file bytes, so it rebuilds the key from
/// these small inputs plus the stored `files_content_hash`. Keeping the key
/// derivation here — shared with the streaming inventory collect path
/// (`FilesContentHashBuilder` + `WorkspaceKeyContext::cache_key`) — is what
/// guarantees a fingerprint-rebuilt key is byte-identical to a freshly
/// computed one.
pub(crate) struct WorkspaceKeyContext<'a> {
    pub(crate) rust_config: &'a crate::config::RustLanguageConfig,
    pub(crate) workspace_root: &'a Path,
    pub(crate) cfg_features: Option<&'a str>,
    pub(crate) config_text: Option<&'a str>,
    pub(crate) test_intent_text: Option<&'a str>,
    pub(crate) suppressions_text: Option<&'a str>,
}

impl WorkspaceKeyContext<'_> {
    #[cfg(test)]
    pub(crate) fn cache_key(&self, files_content_hash: String) -> RepoSeamCacheKey {
        self.cache_key_and_portable_inputs_for_pass(
            files_content_hash,
            &super::workspace::ProviderPass::new(self.workspace_root),
        )
        .0
    }

    /// The key plus the in-tree intermediates it computed on the way (#10166),
    /// so the portable identity is folded from the very bytes the key hashed
    /// and never re-walks the workspace.
    pub(crate) fn cache_key_and_portable_inputs_for_pass(
        &self,
        files_content_hash: String,
        providers: &super::workspace::ProviderPass,
    ) -> (RepoSeamCacheKey, PortableKeyInputs) {
        let workspace_root_hash = hash_str(&self.workspace_root.to_string_lossy());

        // Encode the effective seam limit into the key so capped runs and
        // unbounded runs never share a cache file.
        // An invalid override (#4529) gets its own key, so it can never
        // read a cached unbounded run; the inventory refuses it before any
        // store.
        let seam_limit_key = seam_limit_key_for(repo_exposure_seam_limit());

        let mut workspace_manifests_hash = hash_workspace_manifests(self.workspace_root);
        let manifests_identity = workspace_manifests_hash.clone();
        // An eligible provider changes the domain even on refusal: old entries
        // could pair a key and evidence from different verifications (#16445).
        for (provider, outcome) in [
            (
                "fallible-check",
                providers.anyhow().key_input(|r| &r.validation_digest),
            ),
            (
                "literal-json",
                providers.json().key_input(|r| &r.validation_digest),
            ),
            (
                "proptest-1.11-singleton",
                providers.proptest().key_input(|r| &r.validation_digest),
            ),
            (
                "bolero-0.13.7",
                providers.bolero().key_input(|r| &r.validation_digest),
            ),
        ] {
            if let Some(outcome) = outcome {
                let identity = provider_cache_identity(outcome);
                workspace_manifests_hash = hash_str(&format!(
                    "{workspace_manifests_hash}:provider-pass:{provider}:{identity}"
                ));
            }
        }
        // #12189 (before the Cargo identity, whose unavailable marker must stay
        // the key's suffix): a committed `.snap` file decides whether a file-backed
        // snapshot assertion can fail, so adding, deleting or (un)tracking
        // one must move the key. Existence and tracking are the inputs;
        // content is not.
        let snapshots_identity =
            super::rust_snapshot_files::SnapshotListing::read(self.workspace_root).identity();
        let workspace_manifests_hash = hash_str(&format!(
            "{workspace_manifests_hash}:rust-snapshot-files:{snapshots_identity}"
        ));
        // #15040 (also before the Cargo identity): a workspace member outside
        // the root is read by classification (its crate name and the trait
        // names it declares) but is never walked by discovery, so the corpus
        // content hash does not see it. Fold what is read into the key. A
        // workspace with every member below the root keeps its key.
        let out_of_root_members = super::classify::out_of_root_member_identity(self.workspace_root);
        let has_out_of_root_members = out_of_root_members.is_some();
        let workspace_manifests_hash = match out_of_root_members {
            Some(identity) => hash_str(&format!(
                "{workspace_manifests_hash}:out-of-root-members:{identity}"
            )),
            None => workspace_manifests_hash,
        };
        // #16045 review: a symlinked crate root (`src -> real`,
        // `src/lib.rs -> ../real/lib.rs`) decides which files the repo
        // inventory lists, and the link can move with no manifest or Rust
        // file changing (discovery skips links). Fold where each built root
        // lands into the key. A workspace without linked roots keeps its key.
        let linked_roots_identity = declared_root_identity(self.workspace_root, self.rust_config);
        let workspace_manifests_hash = match &linked_roots_identity {
            Some(identity) => hash_str(&format!(
                "{workspace_manifests_hash}:linked-crate-roots:{identity}"
            )),
            None => workspace_manifests_hash,
        };
        // #17734: the bounded workspace listing answers negative questions
        // (no other manifest owns a binary's macros, no Cargo target compiles
        // a stray file, nothing else reaches an orphan) only while no symlink
        // can hide an owner, and a link can appear, move or go with no
        // manifest or Rust file changing. Fold each link and where it lands
        // into the key. A workspace without symlinks keeps its key, and one
        // without a Cargo manifest is not walked: only the Rust path asks.
        let symlinks_identity = (!workspace_manifest_dir_prefixes(self.workspace_root).is_empty())
            .then(|| super::workspace::workspace_symlink_identity(self.workspace_root))
            .flatten();
        let workspace_manifests_hash = match &symlinks_identity {
            Some(identity) => hash_str(&format!(
                "{workspace_manifests_hash}:workspace-symlinks:{identity}"
            )),
            None => workspace_manifests_hash,
        };
        // The registered-harness premise is producer-owned Cargo metadata.
        // Raw configuration, including malformed bytes and absence, changes
        // that premise independently of Rust sources, HEAD and ripr.toml.
        let workspace_manifests_hash = super::workspace::cargo_input_identity(self.workspace_root)
            .map(|identity| {
                hash_str(&format!(
                    "{workspace_manifests_hash}:cargo-inputs:{identity}"
                ))
            })
            .unwrap_or_else(|| {
                format!("{workspace_manifests_hash}:{CARGO_INPUT_IDENTITY_UNAVAILABLE}")
            });
        let lockfile_hash = hash_named_workspace_files(self.workspace_root, "Cargo.lock");
        let toolchain_hash = hash_str(
            std::env::var("RUSTUP_TOOLCHAIN")
                .or_else(|_| std::env::var("RIPR_TOOLCHAIN"))
                .unwrap_or_else(|_| "unavailable".to_string())
                .as_str(),
        );

        let portable_inputs = PortableKeyInputs {
            manifests: manifests_identity,
            snapshots: snapshots_identity,
            linked_roots: linked_roots_identity,
            symlinks: symlinks_identity,
            lockfile: lockfile_hash.clone(),
            has_out_of_root_members,
        };
        let key = RepoSeamCacheKey {
            schema_version: CACHE_SCHEMA_VERSION.to_string(),
            analyzer_version: crate::build_identity::cache_identity().to_string(),
            workspace_root_hash,
            files_content_hash,
            cfg_features_hash: hash_str(self.cfg_features.unwrap_or("")),
            config_hash: hash_str(self.config_text.unwrap_or("")),
            test_intent_hash: hash_str(self.test_intent_text.unwrap_or("")),
            suppressions_hash: hash_str(self.suppressions_text.unwrap_or("")),
            workspace_manifests_hash,
            lockfile_hash,
            toolchain_hash,
            seam_limit_key,
        };
        (key, portable_inputs)
    }
}

#[cfg(test)]
impl WorkspaceState<'_> {
    pub(crate) fn cache_key(&self) -> RepoSeamCacheKey {
        WorkspaceKeyContext {
            rust_config: &Default::default(),
            workspace_root: self.workspace_root,
            cfg_features: self.cfg_features,
            config_text: self.config_text,
            test_intent_text: self.test_intent_text,
            suppressions_text: self.suppressions_text,
        }
        .cache_key(files_content_hash(self.files))
    }
}

/// Corpus fingerprint cache schema. Separate directory from the classified
/// seam cache so the tiny mapping files can evolve independently; old
/// directories are gc'd on `cargo clean` like the other cache layers.
///
/// `0.1` → `0.2`: the fingerprint mixes in the unix ctime (inode change
/// time) on unix platforms, closing the mtime-preserving-rewrite residual
/// there. Old `0.1` mappings were computed without ctime and must never
/// match a `0.2` fingerprint, so they are orphaned in the `0.1` directory.
///
/// Cache admission after #3848: on a platform with no content-change
/// witness, [`corpus_fingerprint`] returns `None`, so neither
/// `lookup` nor `store` can be reached with a fingerprint at all. Every
/// mapping written by an earlier build on such a platform — including
/// `0.2` entries this very version wrote before the repair — is therefore
/// unreachable by construction rather than by version comparison, and the
/// #3848 retained schema `0.2` because the unix validity rule did not change;
/// the integrity transition below invalidates those unsigned mappings.
/// 0.2 -> 0.3: typed semantic-body integrity (#4382); unsigned generations cold-recompute.
/// 0.3 -> 0.4: device and inode bind replacement file identity (#7850).
/// Earlier mappings remain on disk but cannot admit replacement-file reuse.
pub(crate) const CORPUS_FINGERPRINT_CACHE_SCHEMA_VERSION: &str = "0.4";

/// Cheap corpus signature: FNV-1a over sorted
/// `(relative path, mtime secs, mtime nanos, size, ctime secs, ctime
/// nanos, device, inode)` tuples for every file in `files` (paths relative to `root`).
/// Stat-only — no file contents are read. Returns `None` on any platform
/// without a content-change witness (see below), when any file cannot be
/// stat'd, or when a file has no portable mtime; callers must then fall
/// back to the full content read, which is always correct.
///
/// Platform rule (issue #3848). A stat-only signature may only grant
/// authoritative reuse where some field in it is guaranteed to move on an
/// ordinary content write — a *content-change witness*. On unix the
/// ctime mix-in is that witness: ctime
/// bumps on ANY content or metadata write — including writes by tools
/// that restore mtime (`rsync -a`, `cp --preserve=timestamps`, archive
/// extractors) — so a same-size content rewrite with a preserved mtime
/// still invalidates the fingerprint, provided the filesystem records ctime
/// at a granularity that separates successive writes (measured at 57µs minimum
/// separation on ns-resolution filesystems). On a filesystem whose ctime
/// granularity cannot separate two writes in one tick, two ordinary writes can
/// reproduce the tuple; the witness claim does not extend there.
///
/// On a platform with no such field the signature would remain
/// mtime+size only, where an ordinary same-length edit that restores the
/// modification time reproduces the whole tuple and would serve a stale
/// aggregate hash — stale seam evidence and classification, not merely
/// stale telemetry. Rather than infer an unproven change counter from
/// another native field, this function refuses to produce a signature at
/// all there, and every consumer degrades to the read-everything path.
/// The per-file fact cache is keyed independently on content and is not
/// affected.
///
/// Where a signature is produced, the direction is additionally bounded
/// by the write path, which only stores a mapping when the fingerprint is
/// identical before and after the content read, so a fingerprint hit can
/// never select a hash derived from a corpus with a *different*
/// signature.
pub(crate) fn corpus_fingerprint(root: &Path, files: &[PathBuf]) -> Option<String> {
    #[cfg(unix)]
    {
        stat_signature(root, files)
    }
    // No field of a non-unix stat tuple is known to move on every content
    // write, so refuse to produce a signature at all rather than hand
    // callers one that a same-length mtime-restoring edit reproduces.
    #[cfg(not(unix))]
    {
        let _ = (root, files);
        None
    }
}

/// One Unix stat observation. Keeping extraction and encoding separate lets
/// recorded tuples exercise replacement identity without racing live ctimes.
#[cfg(unix)]
#[derive(Clone, Copy)]
struct StatWitness {
    modified: std::time::Duration,
    len: u64,
    ctime: i64,
    ctime_nsec: i64,
    device: u64,
    inode: u64,
}

#[cfg(unix)]
impl StatWitness {
    fn from_metadata(metadata: &std::fs::Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            modified: metadata
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?,
            len: metadata.len(),
            ctime: observed_ctime_secs(metadata.ctime()),
            ctime_nsec: metadata.ctime_nsec(),
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }

    fn entry(self, path: &Path) -> String {
        // Preserve the schema 0.4 tuple bytes. ctime witnesses writes to one
        // inode; device and inode also bind replacement-file identity.
        format!(
            "{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}",
            path.to_string_lossy().replace('\\', "/"),
            self.modified.as_secs(),
            self.modified.subsec_nanos(),
            self.len,
            self.ctime,
            self.ctime_nsec,
            self.device,
            self.inode
        )
    }
}

/// The change time the witness compares. Production reads it unchanged; unit
/// tests may add a per-thread skew so an inode-change-time movement is
/// injected deterministically instead of depending on the filesystem's ctime
/// granularity (#18023).
#[cfg(all(unix, not(test)))]
fn observed_ctime_secs(ctime: i64) -> i64 {
    ctime
}

#[cfg(all(unix, test))]
fn observed_ctime_secs(ctime: i64) -> i64 {
    ctime.wrapping_add(ctime_skew_tests::current())
}

/// Test-only injection of a ctime movement into the stat witness, scoped to
/// the calling thread and restored on drop.
#[cfg(all(unix, test))]
pub(crate) mod ctime_skew_tests;

/// The stat-only signature itself. Compiled only where the ctime witness
/// that makes it sound exists (issue #3848).
#[cfg(unix)]
fn stat_signature(root: &Path, files: &[PathBuf]) -> Option<String> {
    let mut entries: Vec<String> = Vec::with_capacity(files.len());
    for path in files {
        let metadata = std::fs::metadata(root.join(path)).ok()?;
        entries.push(StatWitness::from_metadata(&metadata)?.entry(path));
    }
    Some(hash_stat_entries(entries))
}

#[cfg(unix)]
fn hash_stat_entries(mut entries: Vec<String>) -> String {
    entries.sort();
    let mut buf = String::new();
    for entry in &entries {
        buf.push_str(entry);
        buf.push('\n');
    }
    hash_str(&buf)
}

/// On-disk shape for the corpus fingerprint mapping. One file per
/// fingerprint, mirroring the one-file-per-key layout of the other cache
/// layers; the embedded fields are re-verified on load so a hash collision
/// or a stale file degrades to a miss instead of a wrong hash.
#[derive(serde::Serialize, serde::Deserialize)]
struct CorpusFingerprintEnvelope {
    #[serde(default, skip_serializing)]
    payload_digest: Option<String>,
    fingerprint_cache_schema_version: String,
    workspace_root_hash: String,
    fingerprint: String,
    files_content_hash: String,
}

/// Maps a corpus fingerprint (stat-only signature) to the aggregate
/// `files_content_hash` previously computed for that exact signature
/// (issue #2108). A hit lets the cache-key path skip reading the whole
/// corpus; a miss costs nothing beyond the stats already performed.
///
/// Layout:
///
/// ```text
/// {workspace_root}/target/ripr/cache/repo-corpus-fingerprint/{schema_version}/{fingerprint}.json
/// ```
/// Typed outcome of a corpus fingerprint mapping read (issue #3859).
/// `Missing` is a cold cache; `Corrupt` is a present-but-undecodable
/// entry; `Incompatible` names the field that rejected a decodable
/// entry (schema version, workspace root, or fingerprint).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CorpusFingerprintLookup {
    Hit(String),
    Missing,
    Corrupt(String),
    Incompatible(String),
}

pub(crate) struct RepoCorpusFingerprintCache {
    dir: PathBuf,
}

impl RepoCorpusFingerprintCache {
    pub(crate) fn at(workspace_root: &Path) -> Self {
        Self {
            dir: cache_layer_dir(workspace_root, CacheLayer::CorpusFingerprint)
                .join(CORPUS_FINGERPRINT_CACHE_SCHEMA_VERSION),
        }
    }

    /// Construct at an already resolved cache `base` (doctor's probe list).
    fn at_base(base: &Path) -> Self {
        Self {
            dir: base
                .join(CacheLayer::CorpusFingerprint.name())
                .join(CORPUS_FINGERPRINT_CACHE_SCHEMA_VERSION),
        }
    }

    /// The entry directory this cache writes into, with whether storing
    /// there also creates subdirectories. `store` writes entry files
    /// directly in `dir` and creates no subdirectory, hence `false`.
    pub(crate) fn entry_dir(&self) -> (PathBuf, bool) {
        (self.dir.clone(), false)
    }

    /// Construct a cache at an explicit directory (tests use this to
    /// avoid touching the real workspace).
    #[cfg(test)]
    pub(crate) fn at_dir(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Return the stored aggregate content hash for `fingerprint`, or
    /// `None` when no entry exists, the entry is unreadable/corrupt, or
    /// the entry belongs to a different schema version, workspace root, or
    /// fingerprint. Every failure mode is a conservative miss: the caller
    /// then recomputes the hash from file contents exactly as before.
    pub(crate) fn lookup(&self, workspace_root: &Path, fingerprint: &str) -> Option<String> {
        match self.lookup_detailed(workspace_root, fingerprint) {
            CorpusFingerprintLookup::Hit(files_content_hash) => Some(files_content_hash),
            CorpusFingerprintLookup::Missing
            | CorpusFingerprintLookup::Corrupt(_)
            | CorpusFingerprintLookup::Incompatible(_) => None,
        }
    }

    /// Typed form of [`Self::lookup`] (issue #3859). Distinguishes a cold
    /// cache (`Missing`) from a present-but-unusable entry so callers can
    /// name their fallback reason instead of treating every miss alike.
    /// Behavior is identical to `lookup`: only a fully compatible entry
    /// yields its hash.
    pub(crate) fn lookup_detailed(
        &self,
        workspace_root: &Path,
        fingerprint: &str,
    ) -> CorpusFingerprintLookup {
        let path = self.entry_path(fingerprint);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => return CorpusFingerprintLookup::Missing,
        };
        let envelope = match codec::decode_corpus_fingerprint(&bytes) {
            Ok(envelope) => envelope,
            Err(reason) => return CorpusFingerprintLookup::Corrupt(reason),
        };
        if envelope.fingerprint_cache_schema_version != CORPUS_FINGERPRINT_CACHE_SCHEMA_VERSION {
            return CorpusFingerprintLookup::Incompatible(format!(
                "schema {}",
                envelope.fingerprint_cache_schema_version
            ));
        }
        if envelope.workspace_root_hash != hash_str(&workspace_root.to_string_lossy()) {
            return CorpusFingerprintLookup::Incompatible("workspace root".to_owned());
        }
        if envelope.fingerprint != fingerprint {
            return CorpusFingerprintLookup::Incompatible("fingerprint".to_owned());
        }
        if let Err(reason) = envelope.validate_integrity() {
            return CorpusFingerprintLookup::Corrupt(reason);
        }
        CorpusFingerprintLookup::Hit(envelope.files_content_hash)
    }

    /// Persist `fingerprint -> files_content_hash`. Written to a temp file
    /// in the same directory and renamed into place so a concurrent reader
    /// never observes a torn mapping (the fingerprint and the hash are
    /// updated atomically). Best-effort semantics mirror the other cache
    /// layers: an error is reported to the caller, which logs and moves on.
    pub(crate) fn store(
        &self,
        workspace_root: &Path,
        fingerprint: &str,
        files_content_hash: &str,
    ) -> Result<(), String> {
        // `dir` is `<base>/<layer>/<schema>`.
        let base = self
            .dir
            .parent()
            .and_then(Path::parent)
            .unwrap_or(&self.dir);
        if let Some(reason) = cache_store_dir_escape_reason(base, &self.dir) {
            return Err(reason);
        }
        std::fs::create_dir_all(&self.dir)
            .map_err(|err| format!("create corpus fingerprint cache dir failed: {err}"))?;
        let envelope = CorpusFingerprintEnvelope {
            payload_digest: None,
            fingerprint_cache_schema_version: CORPUS_FINGERPRINT_CACHE_SCHEMA_VERSION.to_string(),
            workspace_root_hash: hash_str(&workspace_root.to_string_lossy()),
            fingerprint: fingerprint.to_string(),
            files_content_hash: files_content_hash.to_string(),
        };
        let bytes = codec::encode_corpus_fingerprint(&envelope)?;
        let path = self.entry_path(fingerprint);
        crate::atomic_file::write_cache(&path, &bytes, "corpus fingerprint cache")?;
        Ok(())
    }

    fn entry_path(&self, fingerprint: &str) -> PathBuf {
        self.dir.join(format!("{fingerprint}.json"))
    }
}

/// Schema generation of the persisted module-tree scan bundle.
pub(crate) const MODULE_TREE_SCAN_CACHE_SCHEMA_VERSION: &str = "0.1";

/// Most scans one bundle keeps. A workspace holds a few thousand Rust files;
/// the bound stops a long-lived cache directory from growing with every
/// edit it ever saw.
pub(crate) const MODULE_TREE_SCAN_CACHE_MAX_ENTRIES: usize = 50_000;

/// Key a module-tree scan is stored under: the file-fact cache's content
/// hash plus the byte length of the exact text scanned (#9794).
pub(crate) fn module_tree_scan_key(text: &str) -> String {
    format!("{}-{}", hash_bytes(text.as_bytes()), text.len())
}

/// On-disk bundle of module-tree scans, one per distinct source text. A scan
/// is a pure function of its text, so entries are valid for any workspace
/// and are keyed by content alone.
#[derive(serde::Serialize, serde::Deserialize)]
struct ModuleTreeScanEnvelope {
    #[serde(default, skip_serializing)]
    payload_digest: Option<String>,
    module_tree_scan_cache_schema_version: String,
    analyzer_version: String,
    scans: BTreeMap<String, RustModuleTreeScan>,
}

impl ModuleTreeScanEnvelope {
    fn expected_digest(&self) -> Result<String, String> {
        semantic_body_digest("ripr-cache:ModuleTreeScanEnvelope:v1", self)
    }
    fn validate_integrity(&self) -> Result<(), String> {
        let expected = self.expected_digest()?;
        if self.payload_digest.as_deref() == Some(expected.as_str()) {
            Ok(())
        } else {
            Err("missing or mismatching semantic payload digest".to_owned())
        }
    }
}

/// Whether a non-empty `RIPR_CACHE_DIR` moves the cache off the default
/// `target/ripr/cache` base for this process.
pub(crate) fn cache_base_is_relocated() -> bool {
    std::env::var(CACHE_DIR_ENV).is_ok_and(|value| !value.trim().is_empty())
}

/// Repository-relative path of the module-tree scan bundle under the default
/// cache base (no `RIPR_CACHE_DIR`). The repair edit cage treats this one
/// fixed-name derived file as unbound attempt state (#15060).
pub(crate) fn module_tree_scan_bundle_default_relative_path() -> String {
    format!(
        "target/ripr/cache/{}/{MODULE_TREE_SCAN_CACHE_SCHEMA_VERSION}/scans.json",
        CacheLayer::ModuleTreeScans.name()
    )
}

/// Persists the module-graph walk's per-file scans between runs so a warm
/// check skips the parse that produced them. Layout:
///
/// ```text
/// {cache_base}/repo-module-tree-scans/{schema_version}/scans.json
/// ```
///
/// Every failure (untrusted base, unreadable, corrupt, other build) reads as
/// an empty bundle and the walk scans from source exactly as before.
pub(crate) struct RepoModuleTreeScanCache {
    dir: PathBuf,
    base: PathBuf,
}

impl RepoModuleTreeScanCache {
    pub(crate) fn at(workspace_root: &Path) -> Self {
        let dir = cache_layer_dir(workspace_root, CacheLayer::ModuleTreeScans)
            .join(MODULE_TREE_SCAN_CACHE_SCHEMA_VERSION);
        let base = dir
            .ancestors()
            .nth(2)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| dir.clone());
        Self { dir, base }
    }

    /// Construct at an already resolved cache `base` (doctor's probe list).
    fn at_base(base: &Path) -> Self {
        Self {
            dir: base
                .join(CacheLayer::ModuleTreeScans.name())
                .join(MODULE_TREE_SCAN_CACHE_SCHEMA_VERSION),
            base: base.to_path_buf(),
        }
    }

    /// The entry directory this cache writes into; `store` creates no
    /// subdirectory, hence `false`.
    pub(crate) fn entry_dir(&self) -> (PathBuf, bool) {
        (self.dir.clone(), false)
    }

    #[cfg(test)]
    pub(crate) fn at_dir(dir: PathBuf) -> Self {
        Self {
            base: dir.clone(),
            dir,
        }
    }

    fn entry_path(&self) -> PathBuf {
        self.dir.join("scans.json")
    }

    /// The stored scans, or none when the bundle is absent, unusable, from
    /// another build or fails its integrity check.
    pub(crate) fn load(&self) -> BTreeMap<String, RustModuleTreeScan> {
        if cache_dir_not_a_directory_reason(&self.base)
            .or_else(|| cache_base_untrusted_reason(&self.base))
            .is_some()
        {
            return BTreeMap::new();
        }
        // Bounded read: a bundle above the ceiling is never allocated
        // whole; it degrades to a cold rebuild like any unusable bundle.
        // An unparseable ceiling env falls back to the default ceiling.
        let ceiling =
            module_tree_scan_cache_max_bytes().unwrap_or(MODULE_TREE_SCAN_CACHE_MAX_BYTES);
        let Ok(bytes) = crate::bounded_input::read_with_limit(self.entry_path(), ceiling as u64)
        else {
            return BTreeMap::new();
        };
        let Ok(envelope) = serde_json::from_slice::<ModuleTreeScanEnvelope>(&bytes) else {
            return BTreeMap::new();
        };
        if envelope.module_tree_scan_cache_schema_version != MODULE_TREE_SCAN_CACHE_SCHEMA_VERSION
            || envelope.analyzer_version != crate::build_identity::cache_identity()
            || envelope.validate_integrity().is_err()
        {
            return BTreeMap::new();
        }
        envelope.scans
    }

    /// Replaces the bundle with `scans`, atomically.
    pub(crate) fn store(&self, scans: &BTreeMap<String, RustModuleTreeScan>) -> Result<(), String> {
        if let Some(reason) = cache_dir_not_a_directory_reason(&self.base)
            .or_else(|| cache_base_untrusted_reason(&self.base))
            .or_else(|| cache_store_dir_escape_reason(&self.base, &self.dir))
        {
            return Err(reason);
        }
        std::fs::create_dir_all(&self.dir)
            .map_err(|err| format!("create module tree scan cache dir failed: {err}"))?;
        let envelope = ModuleTreeScanEnvelope {
            payload_digest: None,
            module_tree_scan_cache_schema_version: MODULE_TREE_SCAN_CACHE_SCHEMA_VERSION
                .to_string(),
            analyzer_version: crate::build_identity::cache_identity().to_string(),
            scans: scans.clone(),
        };
        let bytes = encode_integrity_body_compact(&envelope, envelope.expected_digest()?)?;
        crate::atomic_file::write_cache(&self.entry_path(), &bytes, "module tree scan cache")
    }
}

/// Crate-private cache I/O surface. Holds the directory the cache lives
/// in but not in-memory state; safe to construct cheaply per call.
pub(crate) struct RepoSeamFactCache {
    dir: PathBuf,
    sharded_dir: PathBuf,
    /// The cache root probed for repository-supplied entries; see
    /// [`cache_base_untrusted_reason`].
    base: PathBuf,
    untrusted_base_reason: OnceLock<Option<String>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CacheStoreStatus {
    pub(crate) label: String,
    /// One-line stderr notice when the store succeeded without caching, naming the next step.
    pub(crate) advisory: Option<String>,
}

impl RepoSeamFactCache {
    /// Construct a cache rooted at the workspace's `target/ripr/cache/...`.
    pub(crate) fn at(workspace_root: &Path) -> Self {
        Self::at_named(
            workspace_root,
            ClassifiedCacheFamily::SeamFacts,
            CACHE_SCHEMA_VERSION,
        )
    }

    /// Construct the separate compact-classified cache (published alongside
    /// the full family; no production format reads it since #18294). It deliberately does not share entries with full repo
    /// exposure because compact evidence omits the large related-test payload.
    pub(crate) fn at_compact_classified(workspace_root: &Path) -> Self {
        Self::at_named(
            workspace_root,
            ClassifiedCacheFamily::CompactClassifiedSeams,
            COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION,
        )
    }

    /// Cheap cache-presence probe for invocation-time cost disclosure (#12505).
    ///
    /// Every cache-backed format, the repo-exposure summary included
    /// (#18294), reads the full classified family.
    pub(crate) fn seam_facts_cache_has_stored_entries(workspace_root: &Path) -> bool {
        Self::at(workspace_root).has_stored_entries()
    }

    fn at_named(
        workspace_root: &Path,
        family: ClassifiedCacheFamily,
        schema_version: &str,
    ) -> Self {
        let (layer, sharded_layer) = family.layers();
        let dir = cache_layer_dir(workspace_root, layer).join(schema_version);
        // `{base}/{layer}/{version}`: the cache base is two components up,
        // derived lexically as in `RepoFileFactCache::at`.
        let base = dir
            .ancestors()
            .nth(2)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| dir.clone());
        Self::rooted_at(
            dir,
            cache_layer_dir(workspace_root, sharded_layer)
                .join(schema_version)
                .join(SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION),
            base,
        )
    }

    /// Construct at an already resolved cache `base` (doctor's probe list).
    fn at_base(base: &Path, family: ClassifiedCacheFamily, schema_version: &str) -> Self {
        let (layer, sharded_layer) = family.layers();
        Self::rooted_at(
            base.join(layer.name()).join(schema_version),
            base.join(sharded_layer.name())
                .join(schema_version)
                .join(SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION),
            base.to_path_buf(),
        )
    }

    /// The entry directories this cache writes into, each with whether
    /// publishing there also creates subdirectories. Single entries are
    /// files written directly in `dir`; sharded publication creates a
    /// per-key directory and a generation directory under `sharded_dir`
    /// (see `publish_sharded_generation`), hence `true` only there.
    pub(crate) fn entry_dirs(&self) -> [(PathBuf, bool); 2] {
        [(self.dir.clone(), false), (self.sharded_dir.clone(), true)]
    }

    /// The authoritative entries this cache holds. A published entry is a
    /// single-entry `*.json` file, or a per-key sharded directory holding
    /// `manifest.json`; publication `.lock` files, temporary files and empty
    /// key directories left by a skipped or failed store are not entries, so
    /// they never earn a warm-rerun promise. A completed publication may be
    /// monolithic (one file in the plain layer) or windowed (one manifest per
    /// key in the sharded layer), so both layers are counted the way the
    /// reader counts them. One authority, so a caller cannot read a
    /// publication as empty by looking at only one layer.
    pub(crate) fn stored_entry_paths(&self) -> Result<Vec<PathBuf>, String> {
        let mut entries = Vec::new();
        for (dir, sharded) in self.entry_dirs() {
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in read.flatten() {
                let path = entry.path();
                if sharded {
                    let manifest = path.join("manifest.json");
                    if manifest.is_file() {
                        entries.push(manifest);
                    }
                } else if path
                    .extension()
                    .is_some_and(|extension| extension == "json")
                    && path.is_file()
                {
                    entries.push(path);
                }
            }
        }
        entries.sort();
        Ok(entries)
    }

    /// True when either cache layer directory contains at least one entry.
    pub(crate) fn has_stored_entries(&self) -> bool {
        self.stored_entry_paths()
            .map(|entries| !entries.is_empty())
            .unwrap_or(false)
    }

    pub(crate) fn rooted_at(dir: PathBuf, sharded_dir: PathBuf, base: PathBuf) -> Self {
        Self {
            dir,
            sharded_dir,
            base,
            untrusted_base_reason: OnceLock::new(),
        }
    }

    /// Construct a cache at an explicit directory (tests use this to
    /// avoid touching the real workspace).
    #[cfg(test)]
    pub(crate) fn at_dir(dir: PathBuf) -> Self {
        Self::rooted_at(dir.clone(), dir.join("sharded"), dir)
    }

    /// Load the classified payload and limit metadata in cache tests.
    #[cfg(test)]
    pub(crate) fn load_classified_seams(
        &self,
        key: &RepoSeamCacheKey,
    ) -> Result<CacheLoad<ClassifiedSeamsWithLimit>, String> {
        Ok(match self.load_classified_seams_with_fallback(key)? {
            CacheLoad::Hit((seams, limit_info, _)) => CacheLoad::Hit((seams, limit_info)),
            CacheLoad::Miss => CacheLoad::Miss,
            CacheLoad::CorruptIgnored { reason } => CacheLoad::CorruptIgnored { reason },
        })
    }

    /// Look up a complete classified generation. A cancelled lookup aborts
    /// the analysis via `Err`, separate from ordinary cache misses and
    /// corrupt entries, which callers may recompute.
    pub(crate) fn load_classified_seams_with_fallback(
        &self,
        key: &RepoSeamCacheKey,
    ) -> Result<ClassifiedCacheLoad, String> {
        cancellation::checkpoint()?;
        if !key.is_reusable() {
            return Ok(CacheLoad::Miss);
        }
        let untrusted = self.untrusted_base_reason();
        cancellation::checkpoint()?;
        if let Some(reason) = untrusted {
            return Ok(CacheLoad::CorruptIgnored {
                reason: reason.to_owned(),
            });
        }
        match self.load_single_classified_seams(key)? {
            CacheLoad::Miss => self.load_sharded_classified_seams(key),
            other => Ok(other),
        }
    }

    fn load_single_classified_seams(
        &self,
        key: &RepoSeamCacheKey,
    ) -> Result<ClassifiedCacheLoad, String> {
        let path = self.entry_path(key);
        let bytes = read_classified_cache_file(&path);
        cancellation::checkpoint()?;
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(CacheLoad::Miss),
            Err(err) => return Ok(corrupt_entry(&path, format!("read failed: {err}"))),
        };
        let envelope = codec::decode(&bytes);
        cancellation::checkpoint()?;
        let envelope = match envelope {
            Ok(envelope) => envelope,
            Err(reason) => return Ok(corrupt_entry(&path, reason)),
        };
        if !envelope.matches_key(key) {
            // Two keys can hash to the same file name.
            return Ok(CacheLoad::Miss);
        }
        let integrity = envelope.validate_integrity();
        cancellation::checkpoint()?;
        if let Err(reason) = integrity {
            return Ok(corrupt_entry(&path, reason));
        }
        Ok(CacheLoad::Hit((
            envelope.classified_seams,
            envelope.seam_limit_info,
            envelope.lexical_fallback_files,
        )))
    }

    #[cfg(test)]
    pub(crate) fn store_compact_classified_seams_with_limit(
        &self,
        key: &RepoSeamCacheKey,
        seams: &[ClassifiedSeam],
        store_limit: usize,
    ) -> Result<CacheStoreStatus, String> {
        self.store_compact_classified_seams_with_limit_and_fallback(key, seams, &[], store_limit)
    }

    // Test-only on the joined tree: production publishes compact windows
    // through `seam_inventory::compact_prefill` (#18294 retired the reader).
    #[cfg(test)]
    pub(crate) fn store_compact_classified_seams_with_limit_and_fallback(
        &self,
        key: &RepoSeamCacheKey,
        seams: &[ClassifiedSeam],
        lexical_fallback_files: &[PathBuf],
        store_limit: usize,
    ) -> Result<CacheStoreStatus, String> {
        self.store_classified_seams_with_limit_and_fallback(
            key,
            seams,
            None,
            lexical_fallback_files,
            store_limit,
        )
    }

    /// Publish complete compact evidence while retaining one producer window at a time.
    pub(crate) fn store_compact_classified_windows(
        &self,
        key: &RepoSeamCacheKey,
        total_seams: usize,
        lexical_fallback_files: &[PathBuf],
        window_limit: usize,
        producer: impl FnMut(usize) -> Result<Option<Vec<ClassifiedSeam>>, String>,
    ) -> Result<CacheStoreStatus, String> {
        store::publish_compact_windows(
            self,
            key,
            total_seams,
            lexical_fallback_files,
            window_limit,
            classified_seam_cache_encoded_shard_ceiling_bytes()?,
            producer,
        )
    }

    /// Store classified seams with the given cache-store limit.
    ///
    /// `limit_info` is `Some(...)` when this is a truncated run (seam limit
    /// was applied); `None` for a complete run. The value is persisted in the
    /// cache envelope so a warm-path load can return the correct `run_status`.
    #[cfg(test)]
    pub(crate) fn store_classified_seams_with_limit(
        &self,
        key: &RepoSeamCacheKey,
        seams: &[ClassifiedSeam],
        limit_info: Option<&CachedSeamLimitInfo>,
        store_limit: usize,
    ) -> Result<CacheStoreStatus, String> {
        self.store_classified_seams_with_limit_and_fallback(
            key,
            seams,
            limit_info,
            &[],
            store_limit,
        )
    }

    pub(crate) fn store_classified_seams_with_limit_and_fallback(
        &self,
        key: &RepoSeamCacheKey,
        seams: &[ClassifiedSeam],
        limit_info: Option<&CachedSeamLimitInfo>,
        lexical_fallback_files: &[PathBuf],
        store_limit: usize,
    ) -> Result<CacheStoreStatus, String> {
        let byte_ceiling = classified_seam_cache_encoded_shard_ceiling_bytes()?;
        store::publish_classified_generation(
            self,
            key,
            seams,
            limit_info,
            lexical_fallback_files,
            store_limit,
            byte_ceiling,
        )
    }

    fn entry_path(&self, key: &RepoSeamCacheKey) -> PathBuf {
        self.dir.join(key.filename())
    }

    /// `Some(reason)` when entries under this cache root cannot be trusted as
    /// ripr's own output; evaluated once per instance.
    fn untrusted_base_reason(&self) -> Option<&str> {
        self.untrusted_base_reason
            .get_or_init(|| cache_base_untrusted_reason(&self.base))
            .as_deref()
    }

    fn load_sharded_classified_seams(
        &self,
        key: &RepoSeamCacheKey,
    ) -> Result<ClassifiedCacheLoad, String> {
        cancellation::checkpoint()?;
        let manifest_path = self.sharded_manifest_path(key);
        let bytes = read_classified_cache_file(&manifest_path);
        cancellation::checkpoint()?;
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(CacheLoad::Miss),
            Err(err) => {
                return Ok(CacheLoad::CorruptIgnored {
                    reason: format!("read sharded manifest failed: {err}"),
                });
            }
        };
        let manifest = codec::decode_sharded_manifest(&bytes);
        cancellation::checkpoint()?;
        let manifest = match manifest {
            Ok(manifest) => manifest,
            Err(reason) => return Ok(CacheLoad::CorruptIgnored { reason }),
        };
        if !manifest.matches_key(key) {
            return Ok(CacheLoad::Miss);
        }
        let integrity = manifest.validate_integrity();
        cancellation::checkpoint()?;
        if let Err(reason) = integrity {
            return Ok(corrupt_entry(&manifest_path, reason));
        }
        if manifest.shards.is_empty() && manifest.total_seams != 0 {
            return Ok(CacheLoad::CorruptIgnored {
                reason: "sharded manifest has no shards for non-empty seam payload".to_string(),
            });
        }
        if manifest.shard_count != manifest.shards.len() {
            return Ok(CacheLoad::CorruptIgnored {
                reason: format!(
                    "sharded manifest expected {} shards but listed {}",
                    manifest.shard_count,
                    manifest.shards.len()
                ),
            });
        }
        // The declared total rides inside the manifest's semantic digest, but
        // that digest is not writer authentication (#4382): a buggy producer
        // can mint an internally valid manifest whose declared total exceeds
        // — or overflows against — the sum of its per-shard counts. Cross-check
        // the declared total against the digest-bound shard list BEFORE
        // `Vec::with_capacity` so the load degrades to the typed
        // corrupt/ignored rebuild instead of aborting on a capacity overflow.
        let shard_list_seams = match manifest
            .shards
            .iter()
            .try_fold(0usize, |sum, shard| sum.checked_add(shard.seams))
        {
            Some(shard_list_seams) => shard_list_seams,
            None => {
                return Ok(CacheLoad::CorruptIgnored {
                    reason: format!(
                        "sharded manifest per-shard counts overflow the declared total {}",
                        manifest.total_seams
                    ),
                });
            }
        };
        if shard_list_seams != manifest.total_seams {
            return Ok(CacheLoad::CorruptIgnored {
                reason: format!(
                    "sharded manifest declared {} seams but shard list sums to {}",
                    manifest.total_seams, shard_list_seams
                ),
            });
        }

        cancellation::checkpoint()?;
        let mut seams = Vec::with_capacity(manifest.total_seams);
        let mut shared_grips = SharedGrips::default();
        // Check between shards and around each byte-bounded unit's decode.
        // A complete shard remains provisional until the generation's final check.
        for (index, shard) in manifest.shards.iter().enumerate() {
            cancellation::checkpoint()?;
            if shard.index != index {
                return Ok(CacheLoad::CorruptIgnored {
                    reason: format!(
                        "sharded manifest index mismatch at position {index}: {}",
                        shard.index
                    ),
                });
            }
            let shard_path =
                match resolve_sharded_cache_file(&self.sharded_entry_dir(key), &shard.file) {
                    Ok(path) => path,
                    Err(reason) => return Ok(CacheLoad::CorruptIgnored { reason }),
                };
            let bytes = read_classified_cache_file(&shard_path);
            cancellation::checkpoint()?;
            let bytes = match bytes {
                Ok(bytes) => bytes,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(CacheLoad::CorruptIgnored {
                        reason: format!("missing sharded cache file {}", shard_path.display()),
                    });
                }
                Err(err) => {
                    return Ok(CacheLoad::CorruptIgnored {
                        reason: format!("read sharded cache file failed: {err}"),
                    });
                }
            };
            let envelope = codec::decode_shard(&bytes);
            cancellation::checkpoint()?;
            let envelope = match envelope {
                Ok(envelope) => envelope,
                Err(reason) => return Ok(corrupt_entry(&shard_path, reason)),
            };
            if !envelope.matches_key(key) {
                return Ok(CacheLoad::CorruptIgnored {
                    reason: format!("sharded cache key mismatch in {}", shard.file),
                });
            }
            let integrity = envelope.validate_integrity();
            cancellation::checkpoint()?;
            if let Err(reason) = integrity {
                return Ok(corrupt_entry(&shard_path, reason));
            }
            if envelope.sharded_cache_schema_version != manifest.sharded_cache_schema_version
                || envelope.shard_index != shard.index
                || envelope.shard_count != manifest.shard_count
            {
                return Ok(CacheLoad::CorruptIgnored {
                    reason: format!("sharded cache metadata mismatch in {}", shard.file),
                });
            }
            if envelope.classified_seams.len() != shard.seams {
                return Ok(CacheLoad::CorruptIgnored {
                    reason: format!(
                        "sharded cache file {} carried {} seams but manifest expected {}",
                        shard.file,
                        envelope.classified_seams.len(),
                        shard.seams
                    ),
                });
            }
            let mut shard_seams = envelope.classified_seams;
            share_grips_across_shards(&mut shard_seams, &mut shared_grips);
            seams.extend(shard_seams);
        }
        if seams.len() != manifest.total_seams {
            return Ok(CacheLoad::CorruptIgnored {
                reason: format!(
                    "sharded cache loaded {} seams but manifest expected {}",
                    seams.len(),
                    manifest.total_seams
                ),
            });
        }
        cancellation::checkpoint()?;
        Ok(CacheLoad::Hit((
            seams,
            manifest.seam_limit_info,
            manifest.lexical_fallback_files,
        )))
    }

    fn sharded_entry_dir(&self, key: &RepoSeamCacheKey) -> PathBuf {
        self.sharded_dir
            .join(key.filename().trim_end_matches(".json"))
    }

    fn sharded_manifest_path(&self, key: &RepoSeamCacheKey) -> PathBuf {
        self.sharded_entry_dir(key).join("manifest.json")
    }
}

/// Each shard decodes its own related-test table, so a test named in two
/// shards arrives as two records. Hand every seam the inventory's one shared
/// record instead (#5341). Within a shard, every seam naming a table row
/// already holds the same record, so each distinct row is looked up once.
fn share_grips_across_shards(seams: &mut [ClassifiedSeam], shared: &mut SharedGrips) {
    let mut by_row: HashMap<*const RelatedTestGrip, Arc<RelatedTestGrip>> = HashMap::new();
    for seam in seams {
        for grip in &mut seam.evidence.related_tests {
            // Keyed by address: live rows have distinct addresses, and a row
            // freed mid-loop has no holder left to look it up again.
            let canonical = by_row
                .entry(Arc::as_ptr(grip))
                .or_insert_with(|| shared.share_arc(grip));
            if !Arc::ptr_eq(grip, canonical) {
                *grip = Arc::clone(canonical);
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileFactCacheStats {
    pub(crate) hits: usize,
    pub(crate) misses: usize,
    pub(crate) corrupt_ignored: usize,
    pub(crate) stores: usize,
    pub(crate) store_errors: usize,
    /// Files whose current content missed the keyed entry while an older
    /// envelope for the same path was present. This is the narrow, owned
    /// content-invalidation signal; other input families remain explicit
    /// `not_available` limitations until they have equivalent provenance.
    pub(crate) invalidated_files: BTreeSet<PathBuf>,
    /// Bounded per-file store-failure rows (path, stage, error). The count
    /// in `store_errors` stays authoritative; rows are diagnostic detail
    /// capped at `MAX_STORE_FAILURE_ROWS`, with the remainder counted in
    /// `store_failures_dropped`.
    pub(crate) store_failures: Vec<FileFactStoreFailure>,
    pub(crate) store_failures_dropped: usize,
}

/// Pipeline stage at which a cache store failed. The first three are assigned
/// at the exact `?` site inside `store_file_facts`, never parsed back out of a
/// message. The last two name the other best-effort store families whose
/// failures were previously only a stderr sentence (#9633): they carry the
/// family as the stage because those stores report one opaque reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileFactStoreStage {
    CreateDir,
    Encode,
    Write,
    ClassifiedSeamStore,
    CorpusFingerprintStore,
}

impl FileFactStoreStage {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            FileFactStoreStage::CreateDir => "create_dir",
            FileFactStoreStage::Encode => "encode",
            FileFactStoreStage::Write => "write",
            FileFactStoreStage::ClassifiedSeamStore => "classified_seam_store",
            FileFactStoreStage::CorpusFingerprintStore => "corpus_fingerprint_store",
        }
    }
}

/// Row identity for a classified-seam store failure: the cache family
/// directory (relative to the cache root), never an absolute path.
pub(crate) const CLASSIFIED_SEAM_STORE_FAILURE_PATH: &str = "repo-seam-facts";
/// Row identity for a corpus-fingerprint store failure.
pub(crate) const CORPUS_FINGERPRINT_STORE_FAILURE_PATH: &str = "repo-corpus-fingerprint";

/// Typed file-fact store failure. Renders as the bare message so every
/// existing `?` and `format!("{err}")` call site keeps working through the
/// `Display` and `From<FileFactStoreError> for String` impls below.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileFactStoreError {
    pub(crate) stage: FileFactStoreStage,
    pub(crate) message: String,
}

impl std::fmt::Display for FileFactStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<FileFactStoreError> for String {
    fn from(error: FileFactStoreError) -> Self {
        error.message
    }
}

/// One retained store-failure row. `path` is repository-relative and
/// portable; absolute roots never enter a row. `stage` is the fixed
/// vocabulary from [`FileFactStoreStage::as_str`], stored rendered so rows
/// stay portable without re-mapping at every consumer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileFactStoreFailure {
    pub(crate) path: PathBuf,
    pub(crate) stage: &'static str,
    pub(crate) error: String,
}

/// Maximum retained store-failure rows per stats object. Past the cap,
/// `store_failures_dropped` counts the remainder.
pub(crate) const MAX_STORE_FAILURE_ROWS: usize = 32;

impl FileFactCacheStats {
    /// Explicit zero-work state (issue #3859): no file fact was read,
    /// reused, recomputed, stored, or invalidated. The no-impact fast
    /// path reports this instead of the counters a full index build
    /// would have produced, so skipped work stays observable rather
    /// than borrowing the previous run's numbers.
    pub(crate) fn zero_work() -> Self {
        Self {
            hits: 0,
            misses: 0,
            corrupt_ignored: 0,
            stores: 0,
            store_errors: 0,
            invalidated_files: BTreeSet::new(),
            store_failures: Vec::new(),
            store_failures_dropped: 0,
        }
    }

    /// Record one store failure against `store_errors`, retaining the
    /// bounded diagnostic row.
    pub(crate) fn record_store_failure(&mut self, path: PathBuf, error: FileFactStoreError) {
        self.store_errors += 1;
        if self.store_failures.len() < MAX_STORE_FAILURE_ROWS {
            self.store_failures.push(FileFactStoreFailure {
                path,
                stage: error.stage.as_str(),
                error: error.message,
            });
        } else {
            self.store_failures_dropped += 1;
        }
    }

    /// Merge another stats snapshot into this one, preserving the bounded
    /// `store_failures` row cap across concatenation (#4975).
    pub(crate) fn merge_from(&mut self, source: &Self) {
        self.hits += source.hits;
        self.misses += source.misses;
        self.corrupt_ignored += source.corrupt_ignored;
        self.stores += source.stores;
        self.store_errors += source.store_errors;
        for failure in source.store_failures.iter().cloned() {
            if self.store_failures.len() < MAX_STORE_FAILURE_ROWS {
                self.store_failures.push(failure);
            } else {
                self.store_failures_dropped += 1;
            }
        }
        self.store_failures_dropped += source.store_failures_dropped;
        self.invalidated_files
            .extend(source.invalidated_files.iter().cloned());
    }

    pub(crate) fn status_label(&self) -> String {
        format!(
            "hits_{}_misses_{}_corrupt_{}_store_errors_{}",
            self.hits, self.misses, self.corrupt_ignored, self.store_errors
        )
    }

    /// When a store failed during a batch, name the retained rows so a
    /// cancellation or deadline error is not mistaken for a cache mismatch
    /// (#6746).
    pub(crate) fn store_failure_diagnostic(&self) -> Option<String> {
        if self.store_errors == 0 {
            return None;
        }
        let mut message = format!("file fact cache store failed {} time(s)", self.store_errors);
        if !self.store_failures.is_empty() {
            let rows: Vec<String> = self
                .store_failures
                .iter()
                .map(|row| {
                    format!(
                        "{} at {} stage: {}",
                        row.path.display(),
                        row.stage,
                        row.error
                    )
                })
                .collect();
            message.push_str(": ");
            message.push_str(&rows.join("; "));
        }
        if self.store_failures_dropped > 0 {
            message.push_str(&format!(
                " ({} additional failure(s) not shown)",
                self.store_failures_dropped
            ));
        }
        Some(message)
    }

    /// Whether this run performed observable file-fact cache work (#4975). The
    /// explicit [`Self::zero_work`] state and a stats object that never
    /// touched the cache both return `false`, so verbose consumers stay silent
    /// instead of printing misleading all-zero passes.
    pub(crate) fn did_work(&self) -> bool {
        self.hits > 0
            || self.misses > 0
            || self.corrupt_ignored > 0
            || self.stores > 0
            || self.store_errors > 0
            || !self.invalidated_files.is_empty()
    }
}

pub(crate) struct RepoFileFactCache {
    /// Entry directory: `{cache_base}/repo-file-facts/{schema_version}`.
    dir: PathBuf,
    /// The path whose existence as a directory gates every read below it:
    /// the resolved cache base (`RIPR_CACHE_DIR`, or the default
    /// `{workspace_root}/target/ripr/cache`) for `at`, and the handed-in
    /// directory itself for `at_dir`.
    base: PathBuf,
    /// Positive discriminator for the Windows cache-warning gap (#4918).
    /// Windows decodes `ERROR_PATH_NOT_FOUND` for a read routed through a
    /// file component as `NotFound` — the same kind as an ordinary absent
    /// entry — so matching the error kind cannot tell an unusable cache
    /// base from a miss. The base is therefore probed positively, at most
    /// once per cache instance (once per build for `at`); `Some` means the
    /// base exists but is not a usable directory, and every lookup is then
    /// corrupt-ignored with that reason so the once-per-build warning
    /// fires while the build re-parses in memory.
    unusable_base_reason: OnceLock<Option<String>>,
    /// [`cache_store_dir_escape_reason`] for `dir`, judged once per instance
    /// rather than once per stored file (#17514).
    store_dir_escape_reason: OnceLock<Option<String>>,
}

/// Positive probe of the cache base: `Some` with a reason naming the
/// condition when the base exists but is not a directory. A missing base
/// stays `None` — that is the ordinary cold cache whose lookups read as
/// `NotFound` and must remain silent misses. A base that cannot be probed
/// also stays `None`; the per-read corrupt path still reports the error
/// kinds it can discriminate. Metadata follows symlinks so a base that
/// resolves to a usable directory keeps its silent warm/cold behavior.
pub(crate) fn cache_dir_not_a_directory_reason(base: &Path) -> Option<String> {
    match std::fs::metadata(base) {
        Ok(metadata) if !metadata.is_dir() => {
            Some(format!("cache dir is not a directory: {}", base.display()))
        }
        _ => None,
    }
}

/// Refusal reason when the cache root holds entries ripr's own run did not
/// write: a file Git tracks under it ships with the repository, so a
/// repository author can plant a digest-valid entry (the digests are unkeyed
/// corruption checks, not authentication; #7780). `None` for a root that
/// does not exist, is untracked, or lies outside any Git work tree.
///
/// Git being unable to answer (dubious ownership, damaged repository,
/// deadline) refuses rather than admits, and the build recomputes cold.
/// Limits: an extracted archive carries no Git evidence, and this does not
/// authenticate entries an untracked process wrote into the root.
///
/// #12432: the tracked branch names the exact bound untrack command, so the
/// post-trap advisory cures the trap instead of only naming it. The branch
/// only fires when Git answered for the work tree containing `base`, so the
/// command is applicable exactly when it is present. The in-file tests pin
/// these reasons with `contains("tracked by Git")`, which appending keeps.
pub(crate) fn cache_base_untrusted_reason(base: &Path) -> Option<String> {
    if !base.is_dir() {
        return None;
    }
    match crate::git::tracked_files_under(base) {
        Ok(false) => None,
        Ok(true) => Some(format!(
            "cache dir {} {TRACKED_CACHE_BASE_MARKER}, so its entries came with the repository \
             rather than from this checkout's ripr and were not used; untrack them or point \
             RIPR_CACHE_DIR outside the repository{}",
            base.display(),
            tracked_cache_base_untrack_clause(base)
        )),
        Err(error) => Some(format!(
            "cache dir {} {UNCONFIRMABLE_CACHE_BASE_MARKER} it holds no tracked \
             files: {error}",
            base.display()
        )),
    }
}

/// Refusal reason when a store's entry directory resolves outside the cache
/// `base` (#17514). The default containment guard judges only `target`,
/// `target/ripr` and its direct children, so a link committed one level lower
/// (a layer such as `repo-file-facts`, or its schema directory) would let
/// `create_dir_all` and the write that follows land wherever the link points.
/// Judged against `base` rather than the workspace so an explicit
/// `RIPR_CACHE_DIR` keeps working. `None` for a missing base: nothing below it
/// exists yet, so nothing below it can be a link.
pub(crate) fn cache_store_dir_escape_reason(base: &Path, dir: &Path) -> Option<String> {
    if !base.is_dir() {
        return None;
    }
    crate::atomic_file::ensure_path_within_root(base, dir, "cache entry").err()
}

/// The stable phrase that marks the tracked-cache-base reason produced by
/// [`cache_base_untrusted_reason`], shared by the producer and the
/// emission classifier so the two cannot drift.
pub(crate) const TRACKED_CACHE_BASE_MARKER: &str = "holds files tracked by Git";

/// The stable phrase that marks the Git-unconfirmable-cache-base reason
/// produced by [`cache_base_untrusted_reason`].
pub(crate) const UNCONFIRMABLE_CACHE_BASE_MARKER: &str =
    "was not used because Git could not confirm";

/// Whether `reason` is one of the run-stable cache-base classifications (the
/// tracked base or the base Git could not confirm), as opposed to an
/// ordinary per-entry corruption reason (#12432). Both base-class reasons
/// name their base, so every lookup in every build keyed to the same base
/// carries the byte-identical string — the property that makes emission
/// deduplication lossless.
pub(crate) fn is_base_untrusted_reason(reason: &str) -> bool {
    reason.starts_with("cache dir ")
        && (reason.contains(TRACKED_CACHE_BASE_MARKER)
            || reason.contains(UNCONFIRMABLE_CACHE_BASE_MARKER))
}

/// One stderr report per distinct untrusted cache base per process (#12432).
/// The base-class reasons are byte-identical in every lookup of every build
/// keyed to the same base (each names its own base path), so a later
/// emission would repeat one line — a diff run builds the index several
/// times (admission query, main build, reach builds) and every build would
/// print the trap's advisory again. Ordinary per-entry corruption reasons
/// can differ between builds, so they never reach this guard and keep
/// today's per-build count+first-reason line. Keyed by the reason string,
/// which embeds its base: a second base still reports, and a long-lived LSP
/// sidecar keeps per-base reporting instead of a global mute. `true` when
/// the caller should emit; a poisoned guard degrades to today's
/// repeat-per-build behavior.
pub(crate) fn claim_base_untrusted_reason_emission(reason: &str) -> bool {
    if !is_base_untrusted_reason(reason) {
        return true;
    }
    static REPORTED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    REPORTED
        .lock()
        .map(|mut reported| reported.insert(reason.to_owned()))
        .unwrap_or(true)
}

/// The `; exact untrack command: …` clause for a tracked cache base
/// (#12432), or the empty string when the command cannot be named safely —
/// the advisory then keeps the category advice. Three refusals: the
/// work-tree root or the base's repo-relative pathspec cannot be
/// established (no wrong-repository command); Git cannot list the indexed
/// paths under the base; or a listed indexed path lies outside ripr's
/// registered cache layers — a relocated `RIPR_CACHE_DIR` may share its
/// directory with the project's own tracked files, and a base-wide
/// `git rm --cached -r` would untrack files ripr neither created nor owns
/// (PR #12582 review). When every indexed path is ripr's, the command binds
/// `-C` to the containing work-tree root with the repo-relative base
/// pathspec, so a relocated-but-ripr-owned base spells a runnable cure just
/// like the default base does.
fn tracked_cache_base_untrack_clause(base: &Path) -> String {
    let canonical = std::fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    let Some(toplevel) =
        crate::git::discovered_work_tree_toplevel(&canonical, std::time::Duration::from_secs(5))
    else {
        return String::new();
    };
    let Ok(relative) = canonical.strip_prefix(&toplevel) else {
        return String::new();
    };
    if !indexed_paths_all_under_cache_layers(&toplevel, relative) {
        return String::new();
    }
    format!(
        "; exact untrack command: {}",
        super::untrack_artifacts_command(&toplevel, &[relative.to_path_buf()])
    )
}

/// Whether every Git-indexed path under `base_relative` sits in a
/// first component naming a registered cache layer ([`cache_layer_names`])
/// — the directories production caches write into. The tracked branch of
/// [`cache_base_untrusted_reason`] guarantees at least one indexed path
/// exists, so `true` names a set the base-wide untrack command owns
/// entirely; an empty listing (the index moved between the two probes)
/// refuses the same way. Git failing to answer (deadline, dubious
/// ownership, output cap) refuses: the clause is omitted rather than
/// guessed.
fn indexed_paths_all_under_cache_layers(toplevel: &Path, base_relative: &Path) -> bool {
    let pathspec = crate::analysis::artifact_root_pathspec(base_relative);
    let probe = match crate::git::run_git_output_with_deadline_and_limit(
        toplevel,
        &[
            "--literal-pathspecs",
            "ls-files",
            "-z",
            "--",
            pathspec.as_str(),
        ],
        std::time::Duration::from_secs(5),
        64 * 1024,
    ) {
        Ok(probe) => probe,
        Err(_) => return false,
    };
    if !probe.status.success() {
        return false;
    }
    let mut indexed = false;
    for path in String::from_utf8_lossy(&probe.stdout).split('\0') {
        if path.is_empty() {
            continue;
        }
        indexed = true;
        let under_layer = Path::new(path)
            .strip_prefix(base_relative)
            .ok()
            .and_then(|rest| rest.components().next())
            .is_some_and(|first| {
                cache_layer_names()
                    .iter()
                    .any(|layer| first.as_os_str() == *layer)
            });
        if !under_layer {
            return false;
        }
    }
    indexed
}

/// Rebind every serialized fact that names its containing file to the
/// requested path spelling. Owner resolution also reads the file prefix in a
/// function's `SymbolId`, so preserve only the symbol-local suffix. Source
/// declaration targets are not containing-file identities and stay untouched.
fn rebind_file_fact_identity(mut facts: FileFacts, path: &Path) -> FileFacts {
    let old_id_prefix = format!("{}::", crate::analysis::stable_path_text(&facts.path));
    let new_id_prefix = format!("{}::", crate::analysis::stable_path_text(path));
    for function in &mut facts.functions {
        if let Some(suffix) = function.id.0.strip_prefix(&old_id_prefix) {
            function.id = crate::domain::SymbolId(format!("{new_id_prefix}{suffix}"));
        }
        function.file = path.to_path_buf();
    }
    for test in &mut facts.tests {
        test.file = path.to_path_buf();
    }
    facts.path = path.to_path_buf();
    facts
}

impl RepoFileFactCache {
    pub(crate) fn at(workspace_root: &Path) -> Self {
        let dir = cache_layer_dir(workspace_root, CacheLayer::FileFacts)
            .join(FILE_FACT_CACHE_SCHEMA_VERSION);
        // The registered shape is `{base}/repo-file-facts/{version}`, so the
        // cache base — the `RIPR_CACHE_DIR` (or default) path whose
        // directory-ness the #4918 probe checks — is exactly two components
        // up. Derived lexically rather than re-resolved so `cache_base_dir`
        // stays called only by `cache_layer_dir` (the producer guard in the
        // tests counts its call sites).
        let base = dir
            .ancestors()
            .nth(2)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| dir.clone());
        Self {
            base,
            dir,
            unusable_base_reason: OnceLock::new(),
            store_dir_escape_reason: OnceLock::new(),
        }
    }

    /// Construct at an already resolved cache `base` (doctor's probe list).
    fn at_base(base: &Path) -> Self {
        Self {
            base: base.to_path_buf(),
            dir: base
                .join(CacheLayer::FileFacts.name())
                .join(FILE_FACT_CACHE_SCHEMA_VERSION),
            unusable_base_reason: OnceLock::new(),
            store_dir_escape_reason: OnceLock::new(),
        }
    }

    /// The entry directory this cache writes into, with whether storing
    /// there also creates subdirectories. `store_file_facts` writes entry
    /// files directly in `dir` and creates no subdirectory, hence `false`.
    pub(crate) fn entry_dir(&self) -> (PathBuf, bool) {
        (self.dir.clone(), false)
    }

    #[cfg(test)]
    pub(crate) fn at_dir(dir: PathBuf) -> Self {
        Self {
            base: dir.clone(),
            dir,
            unusable_base_reason: OnceLock::new(),
            store_dir_escape_reason: OnceLock::new(),
        }
    }

    /// `Some(reason)` when the cache base exists but is not a directory.
    /// Evaluated at most once per cache instance and cached, so a build
    /// pays one metadata probe, not one per file lookup.
    fn unusable_base_reason(&self) -> Option<&str> {
        self.unusable_base_reason
            .get_or_init(|| {
                cache_dir_not_a_directory_reason(&self.base)
                    .or_else(|| cache_base_untrusted_reason(&self.base))
            })
            .as_deref()
    }

    /// Normal analysis opts into maintenance even when every lookup hits.
    /// Keep plain cache reads and current-snapshot export free of cleanup.
    pub(crate) fn sweep_stale_temp_files(&self) {
        crate::atomic_file::sweep_stale_temp_files_once(&self.dir);
    }

    pub(crate) fn load_file_facts(&self, key: &RepoFileFactCacheKey) -> CacheLoad<FileFacts> {
        self.load_file_facts_for_path(key, key.file_path())
    }

    /// Load a key hit with the same path spelling a cold parse for
    /// `requested_path` would produce. The normalized key remains the cache
    /// identity; the requested spelling must resolve to that key or miss.
    pub(crate) fn load_file_facts_for_path(
        &self,
        key: &RepoFileFactCacheKey,
        requested_path: &Path,
    ) -> CacheLoad<FileFacts> {
        // An unusable base fails every lookup the same way, but on Windows
        // that failure is indistinguishable from `NotFound` (#4918). The
        // positive base probe classifies the whole layer as corrupt-ignored
        // so the once-per-build warning fires while the build continues
        // with in-memory parses; the run itself never fails.
        if let Some(reason) = self.unusable_base_reason() {
            return CacheLoad::CorruptIgnored {
                reason: reason.to_owned(),
            };
        }
        if !file_fact_paths_equal(requested_path, key.file_path()) {
            return CacheLoad::Miss;
        }
        let path = self.entry_path(key);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return CacheLoad::Miss,
            // A path component that is a file is a missing entry, not a
            // corrupt one: nothing was read, and the store that follows fails
            // for the same reason and is reported once as a store failure
            // row. Counting it here too made one cause two anonymous
            // counters (#9633, audit F-C4-4). Windows already reports this
            // as `NotFound`.
            Err(err) if err.kind() == std::io::ErrorKind::NotADirectory => {
                return CacheLoad::Miss;
            }
            Err(err) => {
                return corrupt_entry(&path, format!("read failed: {err}"));
            }
        };
        match codec::decode_file_facts(&bytes) {
            Ok(DecodedFileFacts {
                envelope,
                digest_matches,
            }) => {
                if envelope.matches_key(key) {
                    if !digest_matches {
                        return corrupt_entry(&path, FILE_FACT_DIGEST_MISMATCH);
                    }
                    CacheLoad::Hit(rebind_file_fact_identity(
                        envelope.file_facts,
                        requested_path,
                    ))
                } else {
                    CacheLoad::Miss
                }
            }
            Err(reason) => corrupt_entry(&path, reason),
        }
    }

    /// Snapshot the cached entries whose header this build could have served,
    /// before the build starts. The caller uses it for miss attribution and
    /// deliberately does not observe entries created during the same build. A
    /// miss against another build's entry means the build changed, not the
    /// file's content.
    ///
    /// The snapshot reads only each entry's header (schema, analyzer, path).
    /// The full decode and integrity check run later, in
    /// [`KnownFilePaths::contains`], and only for the entries of a file that
    /// actually missed, so an entry repaired or removed mid-build is judged as
    /// it is then. The full-decode inventory this replaced re-hashed every
    /// entry in the directory on one miss: on ripr-swarm (~4,500 entries) a
    /// single committed edit cost `ripr check`'s `index_cached_parse` 5.5 s
    /// with it and 2.4 s with the header read.
    pub(crate) fn known_file_paths(&self) -> KnownFilePaths {
        let identity = crate::build_identity::cache_identity();
        let mut candidates: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return KnownFilePaths { candidates };
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Some(header) = read_file_fact_header(&path) else {
                continue;
            };
            if header.file_fact_cache_schema_version == FILE_FACT_CACHE_SCHEMA_VERSION
                && header.analyzer_version == identity
            {
                candidates
                    .entry(file_fact_identity_path(&header.file_path))
                    .or_default()
                    .push(path);
            }
        }
        KnownFilePaths { candidates }
    }

    /// Test-only strict inventory: every header-matching entry must decode for
    /// the current build identity, or the report names the failure (#6746).
    #[cfg(test)]
    pub(crate) fn test_inventory_report(&self) -> Result<(), String> {
        let identity = crate::build_identity::cache_identity();
        let entries = std::fs::read_dir(&self.dir).map_err(|err| {
            format!(
                "read file fact cache dir {} failed: {err}",
                self.dir.display()
            )
        })?;
        let mut problems = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|err| format!("read cache dir entry failed: {err}"))?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(err) => {
                    problems.push(format!("{}: read failed: {err}", path.display()));
                    continue;
                }
            };
            match codec::decode_file_facts(&bytes) {
                Ok(DecodedFileFacts {
                    envelope,
                    digest_matches,
                }) => {
                    if envelope.file_fact_cache_schema_version != FILE_FACT_CACHE_SCHEMA_VERSION {
                        problems.push(format!(
                            "{}: schema {} (expected {})",
                            path.display(),
                            envelope.file_fact_cache_schema_version,
                            FILE_FACT_CACHE_SCHEMA_VERSION
                        ));
                    } else if envelope.analyzer_version != identity {
                        problems.push(format!("{}: analyzer identity mismatch", path.display()));
                    } else if !digest_matches {
                        problems.push(format!(
                            "{}: integrity check failed: {FILE_FACT_DIGEST_MISMATCH}",
                            path.display()
                        ));
                    }
                }
                Err(reason) => {
                    problems.push(format!("{}: decode failed: {reason}", path.display()));
                }
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("\n"))
        }
    }

    pub(crate) fn store_file_facts(
        &self,
        key: &RepoFileFactCacheKey,
        facts: &FileFacts,
    ) -> Result<(), FileFactStoreError> {
        if let Some(message) = self
            .store_dir_escape_reason
            .get_or_init(|| cache_store_dir_escape_reason(&self.base, &self.dir))
        {
            return Err(FileFactStoreError {
                stage: FileFactStoreStage::CreateDir,
                message: message.clone(),
            });
        }
        std::fs::create_dir_all(&self.dir).map_err(|err| FileFactStoreError {
            stage: FileFactStoreStage::CreateDir,
            message: format!("create file fact cache dir failed: {err}"),
        })?;
        // Borrow the key and facts: the owned envelope deep-cloned the whole
        // `FileFacts` (and four key strings) for every cold write only to
        // serialize it once for the digest and once for the entry.
        let envelope = FileFactCacheEnvelopeRef::new(key, facts);
        let bytes =
            codec::encode_file_facts_ref(&envelope).map_err(|message| FileFactStoreError {
                stage: FileFactStoreStage::Encode,
                message,
            })?;
        crate::atomic_file::write_cache(&self.entry_path(key), &bytes, "file fact cache").map_err(
            |message| FileFactStoreError {
                stage: FileFactStoreStage::Write,
                message,
            },
        )?;
        // Load refuses an unusable/untrusted base, but production still
        // parses and stores. Do not delete sibling schema directories there:
        // a Git-tracked `repo-file-facts/1.31` is repository content (#7780).
        if self.unusable_base_reason().is_none() {
            self.prune_stale_schema_siblings_once();
        }
        Ok(())
    }

    fn entry_path(&self, key: &RepoFileFactCacheKey) -> PathBuf {
        self.dir.join(key.filename())
    }

    /// The shared build-retention policy (#7047) over this cache's
    /// production layout `{base}/repo-file-facts/{current-version}`. Skips
    /// `act` for test `at_dir` roots, which write entries directly in `dir`
    /// and must never prune.
    fn with_retention(&self, act: impl FnOnce(&build_retention::BuildRetention<'_>)) {
        let layer_dir = self.base.join(CacheLayer::FileFacts.name());
        if self.dir != layer_dir.join(FILE_FACT_CACHE_SCHEMA_VERSION) {
            return;
        }
        let read_build = rust_file_fact_entry_build;
        act(&build_retention::BuildRetention::new(
            &self.base,
            layer_dir,
            FILE_FACT_CACHE_SCHEMA_VERSION,
            file_fact_schema_rank,
            &read_build,
        ));
    }

    /// Once per run and cache layer directory, after a successful store,
    /// best-effort remove sibling schema directories and other builds'
    /// entries this build can never serve (#7047).
    fn prune_stale_schema_siblings_once(&self) {
        self.with_retention(|retention| retention.prune_once());
    }

    /// Records that this build served a hit, so the prune sees an editor
    /// server that only hits as in use. Called by the fact build when it
    /// serves a hit, not by `load_file_facts` itself, so read-only consumers
    /// (cache export validation) never write.
    pub(crate) fn note_build_use(&self) {
        if self.unusable_base_reason().is_some() {
            return;
        }
        self.with_retention(|retention| retention.note_use());
    }

    /// Entries and bytes in this layer that this build never reads.
    pub(crate) fn reclaimable(&self) -> build_retention::Reclaimable {
        let mut total = build_retention::Reclaimable::default();
        self.with_retention(|retention| total = retention.reclaimable());
        total
    }
}

/// The analyzer identity of a current-schema Rust file-fact entry.
fn rust_file_fact_entry_build(path: &Path) -> Option<String> {
    read_file_fact_header(path)
        .filter(|header| header.file_fact_cache_schema_version == FILE_FACT_CACHE_SCHEMA_VERSION)
        .map(|header| header.analyzer_version)
}

/// Order of a file-fact schema directory, a `{major}.{minor}` decimal
/// generation; `None` for any other name.
fn file_fact_schema_rank(name: &str) -> Option<(u64, u64)> {
    let (major, minor) = name.split_once('.')?;
    let decimal = |part: &str| {
        (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse::<u64>().ok())
            .flatten()
    };
    Some((decimal(major)?, decimal(minor)?))
}

/// Lexical containment under the cache base: no `.` / `..`, and a nonempty
/// relative remainder so the base itself is never a prune target.
fn cache_path_contained_in_base(base: &Path, path: &Path) -> bool {
    if base.as_os_str().is_empty() || path.as_os_str().is_empty() {
        return false;
    }
    let has_dot = |candidate: &Path| {
        candidate.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
    };
    if has_dot(base) || has_dot(path) {
        return false;
    }
    path.strip_prefix(base).is_ok_and(|relative| {
        !relative.as_os_str().is_empty()
            && relative
                .components()
                .all(|component| matches!(component, std::path::Component::Normal(_)))
    })
}

/// Compact cache for [`SeamGripClassCounts`].
#[cfg(test)]
pub(crate) struct RepoSeamCountCache {
    dir: PathBuf,
}

#[cfg(test)]
impl RepoSeamCountCache {
    /// Construct a count cache rooted at the workspace's
    /// `target/ripr/cache/...` (or `RIPR_CACHE_DIR` when set).
    pub(crate) fn at(workspace_root: &Path) -> Self {
        Self {
            dir: cache_layer_dir(workspace_root, CacheLayer::SeamCounts)
                .join(COUNT_CACHE_SCHEMA_VERSION),
        }
    }

    pub(crate) fn load_counts(&self, key: &RepoSeamCacheKey) -> CacheLoad<SeamGripClassCounts> {
        let path = self.entry_path(key);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return CacheLoad::Miss,
            Err(err) => {
                return corrupt_entry(&path, format!("read failed: {err}"));
            }
        };
        match codec::decode_counts(&bytes) {
            Ok(envelope) => {
                if envelope.matches_key(key) {
                    CacheLoad::Hit(envelope.counts)
                } else {
                    CacheLoad::Miss
                }
            }
            Err(reason) => corrupt_entry(&path, reason),
        }
    }

    pub(crate) fn store_counts(
        &self,
        key: &RepoSeamCacheKey,
        counts: &SeamGripClassCounts,
    ) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|err| format!("create count cache dir failed: {err}"))?;
        let envelope = CountCacheEnvelope::new(key.clone(), counts.clone());
        let bytes = codec::encode_counts(&envelope)?;
        let path = self.entry_path(key);
        crate::atomic_file::write_cache(&path, &bytes, "count cache")?;
        Ok(())
    }

    fn entry_path(&self, key: &RepoSeamCacheKey) -> PathBuf {
        self.dir.join(key.filename())
    }
}

/// On-disk shape. The key is embedded so callers can verify on read
/// even though the filename already encodes a hash of the same fields.
#[derive(serde::Serialize, serde::Deserialize)]
struct CacheEnvelope {
    #[serde(default, skip_serializing)]
    payload_digest: Option<String>,
    schema_version: String,
    analyzer_version: String,
    workspace_root_hash: String,
    files_content_hash: String,
    cfg_features_hash: String,
    config_hash: String,
    test_intent_hash: String,
    suppressions_hash: String,
    workspace_manifests_hash: String,
    lockfile_hash: String,
    toolchain_hash: String,
    #[serde(
        serialize_with = "related_test_table::serialize",
        deserialize_with = "related_test_table::deserialize_classified"
    )]
    classified_seams: Vec<ClassifiedSeam>,
    /// `None` means this is a complete run (all seams were analyzed).
    /// `Some(...)` means the run was capped; the renderer uses this to
    /// emit `run_status: "seam_limit_applied"` on a cache hit.
    /// `#[serde(default)]` ensures old cache entries without this field
    /// deserialize as `None` (correct: pre-Slice-B caches were full runs).
    #[serde(default)]
    seam_limit_info: Option<CachedSeamLimitInfo>,
    #[serde(default)]
    lexical_fallback_files: Vec<PathBuf>,
}

#[cfg(test)]
#[derive(serde::Serialize, serde::Deserialize)]
struct CountCacheEnvelope {
    count_cache_schema_version: String,
    schema_version: String,
    analyzer_version: String,
    workspace_root_hash: String,
    files_content_hash: String,
    cfg_features_hash: String,
    config_hash: String,
    test_intent_hash: String,
    suppressions_hash: String,
    workspace_manifests_hash: String,
    lockfile_hash: String,
    toolchain_hash: String,
    counts: SeamGripClassCounts,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FileFactCacheEnvelope {
    #[serde(default, skip_serializing)]
    payload_digest: Option<String>,
    file_fact_cache_schema_version: String,
    analyzer_version: String,
    file_path: PathBuf,
    content_hash: String,
    file_facts: FileFacts,
}

/// Borrowing write-side twin of [`FileFactCacheEnvelope`]. Field names, order
/// and the omitted `payload_digest` match the owned envelope exactly, so the
/// digest and the entry bytes are identical; it only avoids cloning the facts.
#[derive(serde::Serialize)]
struct FileFactCacheEnvelopeRef<'a> {
    file_fact_cache_schema_version: &'a str,
    analyzer_version: &'a str,
    file_path: &'a Path,
    content_hash: &'a str,
    file_facts: &'a FileFacts,
}

impl<'a> FileFactCacheEnvelopeRef<'a> {
    fn new(key: &'a RepoFileFactCacheKey, file_facts: &'a FileFacts) -> Self {
        Self {
            file_fact_cache_schema_version: &key.schema_version,
            analyzer_version: &key.analyzer_version,
            file_path: &key.file_path,
            content_hash: &key.content_hash,
            file_facts,
        }
    }

    #[cfg(test)]
    fn expected_digest(&self) -> Result<String, String> {
        semantic_body_digest(FILE_FACT_ENVELOPE_DIGEST_DOMAIN, self)
    }
}

const FILE_FACT_ENVELOPE_DIGEST_DOMAIN: &str = "ripr-cache:FileFactCacheEnvelope:v1";

/// The envelope fields the inventory needs; serde skips the rest.
#[derive(serde::Deserialize)]
struct FileFactCacheHeader {
    file_fact_cache_schema_version: String,
    analyzer_version: String,
    file_path: PathBuf,
}

/// Bytes read from the front of an entry to find its header. The writer emits
/// the header fields first, a few hundred bytes in all.
const FILE_FACT_HEADER_PREFIX_BYTES: u64 = 8 * 1024;

/// Reads an entry's header from its first bytes, so the inventory does not
/// read or parse the facts body. Falls back to the whole file when the prefix
/// does not hold all three header fields.
fn read_file_fact_header(path: &Path) -> Option<FileFactCacheHeader> {
    use std::io::Read as _;
    let mut prefix = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(FILE_FACT_HEADER_PREFIX_BYTES)
        .read_to_end(&mut prefix)
        .ok()?;
    if let Some(header) = header_from_prefix(split_framed_header(&prefix)) {
        return Some(header);
    }
    serde_json::from_slice(split_framed_header(&std::fs::read(path).ok()?)).ok()
}

/// The body after a framed entry's digest line, without verifying it: the
/// inventory reads identity only, and every admission verifies the digest.
fn split_framed_header(bytes: &[u8]) -> &[u8] {
    if bytes.starts_with(b"sha256:")
        && let Some(sep) = bytes.iter().position(|byte| *byte == b'\n')
    {
        return &bytes[sep + 1..];
    }
    bytes
}

/// Parses keys from the start of the envelope object until the three header
/// fields are found. The truncated remainder is never parsed, so the
/// deserializer's own end-of-object error after an early stop is expected.
fn header_from_prefix(prefix: &[u8]) -> Option<FileFactCacheHeader> {
    use serde::de::{Deserializer as _, MapAccess, Visitor};
    struct HeaderVisitor<'a>(&'a mut Option<FileFactCacheHeader>);
    impl<'de> Visitor<'de> for HeaderVisitor<'_> {
        type Value = ();
        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("a file fact cache envelope")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            let (mut schema, mut analyzer, mut file_path) = (None, None, None);
            while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                match key.as_ref() {
                    "file_fact_cache_schema_version" => schema = Some(map.next_value()?),
                    "analyzer_version" => analyzer = Some(map.next_value()?),
                    "file_path" => file_path = Some(map.next_value()?),
                    _ => {
                        map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                match (schema, analyzer, file_path) {
                    (Some(schema), Some(analyzer), Some(file_path)) => {
                        *self.0 = Some(FileFactCacheHeader {
                            file_fact_cache_schema_version: schema,
                            analyzer_version: analyzer,
                            file_path,
                        });
                        return Ok(());
                    }
                    partial => (schema, analyzer, file_path) = partial,
                }
            }
            Ok(())
        }
    }
    let mut header = None;
    let mut deserializer = serde_json::Deserializer::from_slice(prefix);
    let _ = deserializer.deserialize_map(HeaderVisitor(&mut header));
    header
}

/// Files that had a header-valid cache entry for this build when the snapshot
/// was taken. See [`RepoFileFactCache::known_file_paths`].
#[derive(Default)]
pub(crate) struct KnownFilePaths {
    candidates: HashMap<PathBuf, Vec<PathBuf>>,
}

impl KnownFilePaths {
    /// True when one of `file`'s snapshotted entries still decodes, names
    /// this build and passes its integrity check, the same admission the
    /// full-decode inventory applied to every entry.
    pub(crate) fn contains(&self, file: &Path) -> bool {
        let identity = crate::build_identity::cache_identity();
        let identity_path = file_fact_identity_path(file);
        self.candidates.get(&identity_path).is_some_and(|entries| {
            entries.iter().any(|entry| {
                std::fs::read(entry).ok().is_some_and(|bytes| {
                    codec::decode_file_facts(&bytes).is_ok_and(|decoded| {
                        let envelope = &decoded.envelope;
                        envelope.file_fact_cache_schema_version == FILE_FACT_CACHE_SCHEMA_VERSION
                            && envelope.analyzer_version == identity
                            && file_fact_paths_equal(&envelope.file_path, file)
                            && decoded.digest_matches
                    })
                })
            })
        })
    }

    /// Every snapshotted file that passes [`Self::contains`].
    #[cfg(test)]
    pub(crate) fn validated_paths(&self) -> std::collections::HashSet<PathBuf> {
        self.candidates
            .keys()
            .filter(|file| self.contains(file))
            .cloned()
            .collect()
    }
}

impl FileFactCacheEnvelope {
    #[cfg(test)]
    fn new(key: RepoFileFactCacheKey, file_facts: FileFacts) -> Self {
        Self {
            payload_digest: None,
            file_fact_cache_schema_version: key.schema_version,
            analyzer_version: key.analyzer_version,
            file_path: key.file_path,
            content_hash: key.content_hash,
            file_facts,
        }
    }

    fn matches_key(&self, key: &RepoFileFactCacheKey) -> bool {
        self.file_fact_cache_schema_version == key.schema_version
            && self.analyzer_version == key.analyzer_version
            && file_fact_paths_equal(&self.file_path, &key.file_path)
            && self.content_hash == key.content_hash
    }
}

#[cfg(test)]
impl CountCacheEnvelope {
    fn new(key: RepoSeamCacheKey, counts: SeamGripClassCounts) -> Self {
        Self {
            count_cache_schema_version: COUNT_CACHE_SCHEMA_VERSION.to_string(),
            schema_version: key.schema_version,
            analyzer_version: key.analyzer_version,
            workspace_root_hash: key.workspace_root_hash,
            files_content_hash: key.files_content_hash,
            cfg_features_hash: key.cfg_features_hash,
            config_hash: key.config_hash,
            test_intent_hash: key.test_intent_hash,
            suppressions_hash: key.suppressions_hash,
            workspace_manifests_hash: key.workspace_manifests_hash,
            lockfile_hash: key.lockfile_hash,
            toolchain_hash: key.toolchain_hash,
            counts,
        }
    }

    fn matches_key(&self, key: &RepoSeamCacheKey) -> bool {
        self.count_cache_schema_version == COUNT_CACHE_SCHEMA_VERSION
            && self.schema_version == key.schema_version
            && self.analyzer_version == key.analyzer_version
            && self.workspace_root_hash == key.workspace_root_hash
            && self.files_content_hash == key.files_content_hash
            && self.cfg_features_hash == key.cfg_features_hash
            && self.config_hash == key.config_hash
            && self.test_intent_hash == key.test_intent_hash
            && self.suppressions_hash == key.suppressions_hash
            && self.workspace_manifests_hash == key.workspace_manifests_hash
            && self.lockfile_hash == key.lockfile_hash
            && self.toolchain_hash == key.toolchain_hash
    }
}

impl CacheEnvelope {
    #[cfg(test)]
    fn new(
        key: RepoSeamCacheKey,
        classified_seams: Vec<ClassifiedSeam>,
        seam_limit_info: Option<CachedSeamLimitInfo>,
    ) -> Self {
        Self::new_with_fallback(key, classified_seams, seam_limit_info, Vec::new())
    }

    #[cfg(test)]
    fn new_with_fallback(
        key: RepoSeamCacheKey,
        classified_seams: Vec<ClassifiedSeam>,
        seam_limit_info: Option<CachedSeamLimitInfo>,
        lexical_fallback_files: Vec<PathBuf>,
    ) -> Self {
        Self {
            payload_digest: None,
            schema_version: key.schema_version,
            analyzer_version: key.analyzer_version,
            workspace_root_hash: key.workspace_root_hash,
            files_content_hash: key.files_content_hash,
            cfg_features_hash: key.cfg_features_hash,
            config_hash: key.config_hash,
            test_intent_hash: key.test_intent_hash,
            suppressions_hash: key.suppressions_hash,
            workspace_manifests_hash: key.workspace_manifests_hash,
            lockfile_hash: key.lockfile_hash,
            toolchain_hash: key.toolchain_hash,
            classified_seams,
            seam_limit_info,
            lexical_fallback_files,
        }
    }

    fn matches_key(&self, key: &RepoSeamCacheKey) -> bool {
        self.schema_version == key.schema_version
            && self.analyzer_version == key.analyzer_version
            && self.workspace_root_hash == key.workspace_root_hash
            && self.files_content_hash == key.files_content_hash
            && self.cfg_features_hash == key.cfg_features_hash
            && self.config_hash == key.config_hash
            && self.test_intent_hash == key.test_intent_hash
            && self.suppressions_hash == key.suppressions_hash
            && self.workspace_manifests_hash == key.workspace_manifests_hash
            && self.lockfile_hash == key.lockfile_hash
            && self.toolchain_hash == key.toolchain_hash
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ShardedCacheManifest {
    #[serde(default, skip_serializing)]
    payload_digest: Option<String>,
    sharded_cache_schema_version: String,
    schema_version: String,
    analyzer_version: String,
    workspace_root_hash: String,
    files_content_hash: String,
    cfg_features_hash: String,
    config_hash: String,
    test_intent_hash: String,
    suppressions_hash: String,
    workspace_manifests_hash: String,
    lockfile_hash: String,
    toolchain_hash: String,
    total_seams: usize,
    shard_count: usize,
    shards: Vec<ShardedCacheShardRef>,
    /// See `CacheEnvelope::seam_limit_info`. `#[serde(default)]` provides
    /// backward-compat with pre-Slice-B manifests.
    #[serde(default)]
    seam_limit_info: Option<CachedSeamLimitInfo>,
    #[serde(default)]
    lexical_fallback_files: Vec<PathBuf>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ShardedCacheShardRef {
    index: usize,
    file: String,
    seams: usize,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ShardedCacheEnvelope {
    #[serde(default, skip_serializing)]
    payload_digest: Option<String>,
    sharded_cache_schema_version: String,
    schema_version: String,
    analyzer_version: String,
    workspace_root_hash: String,
    files_content_hash: String,
    cfg_features_hash: String,
    config_hash: String,
    test_intent_hash: String,
    suppressions_hash: String,
    workspace_manifests_hash: String,
    lockfile_hash: String,
    toolchain_hash: String,
    shard_index: usize,
    shard_count: usize,
    #[serde(
        serialize_with = "related_test_table::serialize",
        deserialize_with = "related_test_table::deserialize_classified"
    )]
    classified_seams: Vec<ClassifiedSeam>,
}

impl ShardedCacheManifest {
    fn new(
        key: RepoSeamCacheKey,
        total_seams: usize,
        shard_count: usize,
        shards: Vec<ShardedCacheShardRef>,
        seam_limit_info: Option<CachedSeamLimitInfo>,
        lexical_fallback_files: Vec<PathBuf>,
    ) -> Self {
        Self {
            payload_digest: None,
            sharded_cache_schema_version: SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_string(),
            schema_version: key.schema_version,
            analyzer_version: key.analyzer_version,
            workspace_root_hash: key.workspace_root_hash,
            files_content_hash: key.files_content_hash,
            cfg_features_hash: key.cfg_features_hash,
            config_hash: key.config_hash,
            test_intent_hash: key.test_intent_hash,
            suppressions_hash: key.suppressions_hash,
            workspace_manifests_hash: key.workspace_manifests_hash,
            lockfile_hash: key.lockfile_hash,
            toolchain_hash: key.toolchain_hash,
            total_seams,
            shard_count,
            shards,
            seam_limit_info,
            lexical_fallback_files,
        }
    }

    fn matches_key(&self, key: &RepoSeamCacheKey) -> bool {
        self.sharded_cache_schema_version == SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION
            && self.schema_version == key.schema_version
            && self.analyzer_version == key.analyzer_version
            && self.workspace_root_hash == key.workspace_root_hash
            && self.files_content_hash == key.files_content_hash
            && self.cfg_features_hash == key.cfg_features_hash
            && self.config_hash == key.config_hash
            && self.test_intent_hash == key.test_intent_hash
            && self.suppressions_hash == key.suppressions_hash
            && self.workspace_manifests_hash == key.workspace_manifests_hash
            && self.lockfile_hash == key.lockfile_hash
            && self.toolchain_hash == key.toolchain_hash
    }
}

impl ShardedCacheEnvelope {
    #[cfg(test)]
    fn new(
        key: RepoSeamCacheKey,
        shard_index: usize,
        shard_count: usize,
        classified_seams: Vec<ClassifiedSeam>,
    ) -> Self {
        Self {
            payload_digest: None,
            sharded_cache_schema_version: SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_string(),
            schema_version: key.schema_version,
            analyzer_version: key.analyzer_version,
            workspace_root_hash: key.workspace_root_hash,
            files_content_hash: key.files_content_hash,
            cfg_features_hash: key.cfg_features_hash,
            config_hash: key.config_hash,
            test_intent_hash: key.test_intent_hash,
            suppressions_hash: key.suppressions_hash,
            workspace_manifests_hash: key.workspace_manifests_hash,
            lockfile_hash: key.lockfile_hash,
            toolchain_hash: key.toolchain_hash,
            shard_index,
            shard_count,
            classified_seams,
        }
    }

    fn matches_key(&self, key: &RepoSeamCacheKey) -> bool {
        self.sharded_cache_schema_version == SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION
            && self.schema_version == key.schema_version
            && self.analyzer_version == key.analyzer_version
            && self.workspace_root_hash == key.workspace_root_hash
            && self.files_content_hash == key.files_content_hash
            && self.cfg_features_hash == key.cfg_features_hash
            && self.config_hash == key.config_hash
            && self.test_intent_hash == key.test_intent_hash
            && self.suppressions_hash == key.suppressions_hash
            && self.workspace_manifests_hash == key.workspace_manifests_hash
            && self.lockfile_hash == key.lockfile_hash
            && self.toolchain_hash == key.toolchain_hash
    }
}

#[cfg(test)]
std::thread_local! {
    // Thread-owned counters observe real codec work without interference from parallel tests.
    static INTEGRITY_WORK: std::cell::Cell<(usize, usize, usize)> = const { std::cell::Cell::new((0, 0, 0)) };
    static INTEGRITY_VEC_HIGH_WATER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn note_integrity_envelope() {
    INTEGRITY_WORK.with(|work| {
        let (hashes, bodies, envelopes) = work.get();
        work.set((hashes, bodies, envelopes.saturating_add(1)));
    });
}

#[cfg(not(test))]
fn note_integrity_envelope() {}

#[cfg(test)]
fn record_integrity_vec_len(len: usize) {
    INTEGRITY_VEC_HIGH_WATER.with(|water| water.set(water.get().max(len)));
}

#[cfg(not(test))]
fn record_integrity_vec_len(_len: usize) {}

#[cfg(test)]
pub(super) fn integrity_vec_high_water() -> usize {
    INTEGRITY_VEC_HIGH_WATER.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(super) fn reset_integrity_vec_high_water() {
    INTEGRITY_VEC_HIGH_WATER.with(|water| water.set(0));
}

const PLACEHOLDER_PAYLOAD_DIGEST: &str =
    "sha256:0000000000000000000000000000000000000000000000000000000000000000";

fn placeholder_payload_digest() -> String {
    PLACEHOLDER_PAYLOAD_DIGEST.to_string()
}

fn resolve_sharded_cache_file(dir: &Path, file: &str) -> Result<PathBuf, String> {
    let mut path = dir.to_path_buf();
    let mut saw_component = false;
    for component in file.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(format!("unsafe sharded cache file {file}"));
        }
        if component.contains('\\') || component.contains(':') {
            return Err(format!("unsafe sharded cache file {file}"));
        }
        let mut parts = Path::new(component).components();
        if !matches!(
            (parts.next(), parts.next()),
            (Some(std::path::Component::Normal(_)), None)
        ) {
            return Err(format!("unsafe sharded cache file {file}"));
        }
        path.push(component);
        saw_component = true;
    }
    if !saw_component {
        return Err("sharded cache file is empty".to_string());
    }
    Ok(path)
}

pub(crate) use ripr_contract::cache_integrity::semantic_digest_for_bytes;
use ripr_contract::cache_integrity::{checksummed_body, encode_checksummed_pretty_to_writer};

/// Unkeyed checksum integrity does not authenticate a writer who can recompute the digest.
pub(crate) fn semantic_body_digest<T: serde::Serialize>(
    domain: &str,
    body: &T,
) -> Result<String, String> {
    let digest = ripr_contract::cache_integrity::semantic_body_digest(domain, body)?;
    #[cfg(test)]
    INTEGRITY_WORK.with(|work| {
        let (hashes, bodies, envelopes) = work.get();
        work.set((
            hashes.saturating_add(1),
            bodies.saturating_add(1),
            envelopes,
        ));
    });
    Ok(digest)
}

#[cfg(test)]
pub(crate) fn encode_integrity_body<T: serde::Serialize>(
    body: &T,
    payload_digest: String,
) -> Result<Vec<u8>, String> {
    note_integrity_envelope();
    let bytes = ripr_contract::cache_integrity::encode_integrity_body(body, payload_digest)?;
    record_integrity_vec_len(bytes.len());
    Ok(bytes)
}
/// Compact integrity-body encoder without pretty-printing, for envelopes large
/// enough that indentation would dominate their size (the Python per-file
/// fact store, #10914, and Rust file facts, #9216). Decoding and the digest
/// are unchanged. Work accounting remains owned by this facade.
pub(crate) fn encode_integrity_body_compact<T: serde::Serialize>(
    body: &T,
    payload_digest: String,
) -> Result<Vec<u8>, String> {
    note_integrity_envelope();
    let bytes =
        ripr_contract::cache_integrity::encode_integrity_body_compact(body, payload_digest)?;
    record_integrity_vec_len(bytes.len());
    Ok(bytes)
}
impl CacheEnvelope {
    /// Unsigned typed body binds identity and all serialized served fields in fixed order.
    /// Nested serde-skipped derived state is excluded by the existing serialization contract.
    fn expected_digest(&self) -> Result<String, String> {
        semantic_body_digest(CACHE_ENVELOPE_DIGEST_DOMAIN, self)
    }
    fn validate_integrity(&self) -> Result<(), String> {
        #[cfg(test)]
        tests::record_classified_load(|work| work.validations_started += 1);
        let expected = self.expected_digest()?;
        if self.payload_digest.as_deref() == Some(expected.as_str()) {
            Ok(())
        } else {
            Err("missing or mismatching semantic payload digest".to_owned())
        }
    }
}

impl FileFactCacheEnvelope {
    /// Unsigned typed body binds identity and all serialized served fields in fixed order.
    /// Nested serde-skipped derived state is excluded by the existing serialization contract.
    /// A framed entry is verified over its stored bytes instead; only an
    /// entry without the digest header pays this re-serialization.
    fn expected_digest(&self) -> Result<String, String> {
        semantic_body_digest(FILE_FACT_ENVELOPE_DIGEST_DOMAIN, self)
    }
}

/// A decoded Rust file-fact entry and whether its framed digest matched.
struct DecodedFileFacts {
    envelope: FileFactCacheEnvelope,
    digest_matches: bool,
}

/// Why a decoded entry whose identity matched is not served.
const FILE_FACT_DIGEST_MISMATCH: &str = "missing or mismatching semantic payload digest";

/// Framed on-disk entry: `<digest>\n<compact body>`, where the digest is the
/// semantic digest of exactly the body bytes that follow (byte-identical to
/// [`semantic_body_digest`] of the envelope, because the body is its compact
/// serialization). Compact JSON holds no raw newline, so the first `\n`
/// always ends the header.
fn framed_file_fact_entry(body: &[u8]) -> Vec<u8> {
    let digest = semantic_digest_for_bytes(FILE_FACT_ENVELOPE_DIGEST_DOMAIN, body);
    let mut bytes = Vec::with_capacity(digest.len() + 1 + body.len());
    bytes.extend_from_slice(digest.as_bytes());
    bytes.push(b'\n');
    bytes.extend_from_slice(body);
    bytes
}

/// Splits a framed entry into (digest matches, body); `None` for bytes
/// without a digest header.
fn split_framed_file_fact_entry(bytes: &[u8]) -> Option<(bool, &[u8])> {
    let (header, body) = bytes
        .strip_prefix(b"sha256:".as_slice())
        .and_then(|_| bytes.iter().position(|byte| *byte == b'\n'))
        .map(|sep| (&bytes[..sep], &bytes[sep + 1..]))?;
    #[cfg(test)]
    INTEGRITY_WORK.with(|work| {
        let (hashes, bodies, envelopes) = work.get();
        work.set((hashes.saturating_add(1), bodies, envelopes));
    });
    Some((
        header == semantic_digest_for_bytes(FILE_FACT_ENVELOPE_DIGEST_DOMAIN, body).as_bytes(),
        body,
    ))
}

impl ShardedCacheManifest {
    /// Unsigned typed body binds identity and all serialized served fields in fixed order.
    /// Nested serde-skipped derived state is excluded by the existing serialization contract.
    fn expected_digest(&self) -> Result<String, String> {
        semantic_body_digest(SHARDED_MANIFEST_DIGEST_DOMAIN, self)
    }
    fn validate_integrity(&self) -> Result<(), String> {
        #[cfg(test)]
        tests::record_classified_load(|work| work.validations_started += 1);
        let expected = self.expected_digest()?;
        if self.payload_digest.as_deref() == Some(expected.as_str()) {
            Ok(())
        } else {
            Err("missing or mismatching semantic payload digest".to_owned())
        }
    }
}

impl ShardedCacheEnvelope {
    /// Unsigned typed body binds identity and all serialized served fields in fixed order.
    /// Nested serde-skipped derived state is excluded by the existing serialization contract.
    fn expected_digest(&self) -> Result<String, String> {
        semantic_body_digest(SHARDED_ENVELOPE_DIGEST_DOMAIN, self)
    }
    fn validate_integrity(&self) -> Result<(), String> {
        #[cfg(test)]
        tests::record_classified_load(|work| work.validations_started += 1);
        let expected = self.expected_digest()?;
        if self.payload_digest.as_deref() == Some(expected.as_str()) {
            Ok(())
        } else {
            Err("missing or mismatching semantic payload digest".to_owned())
        }
    }
}

impl CorpusFingerprintEnvelope {
    /// Unsigned typed body binds identity and all serialized served fields in fixed order.
    /// Nested serde-skipped derived state is excluded by the existing serialization contract.
    fn expected_digest(&self) -> Result<String, String> {
        semantic_body_digest("ripr-cache:CorpusFingerprintEnvelope:v1", self)
    }
    fn validate_integrity(&self) -> Result<(), String> {
        let expected = self.expected_digest()?;
        if self.payload_digest.as_deref() == Some(expected.as_str()) {
            Ok(())
        } else {
            Err("missing or mismatching semantic payload digest".to_owned())
        }
    }
}

/// Codec module owns serialization format and integrity emission.
#[cfg(test)]
mod digest_tests;
mod related_test_table;

mod codec {
    #[cfg(test)]
    use super::CountCacheEnvelope;
    use super::{
        CacheEnvelope, CorpusFingerprintEnvelope, FileFactCacheEnvelope, FileFactCacheEnvelopeRef,
        ShardedCacheEnvelope, ShardedCacheManifest,
    };

    #[cfg(test)]
    pub(super) fn encode(envelope: &CacheEnvelope) -> Result<Vec<u8>, String> {
        super::encode_integrity_body(envelope, envelope.expected_digest()?)
    }

    pub(super) fn decode(bytes: &[u8]) -> Result<CacheEnvelope, String> {
        #[cfg(test)]
        super::tests::record_classified_load(|work| work.decodes_started += 1);
        let result = serde_json::from_slice(bytes).map_err(|err| format!("decode failed: {err}"));
        #[cfg(test)]
        super::tests::record_classified_load(|work| work.decodes_finished += 1);
        result
    }

    #[cfg(test)]
    pub(super) fn encode_sharded_manifest(
        manifest: &ShardedCacheManifest,
    ) -> Result<Vec<u8>, String> {
        super::encode_integrity_body(manifest, manifest.expected_digest()?)
    }

    pub(super) fn decode_sharded_manifest(bytes: &[u8]) -> Result<ShardedCacheManifest, String> {
        #[cfg(test)]
        super::tests::record_classified_load(|work| work.decodes_started += 1);
        let result = serde_json::from_slice(bytes)
            .map_err(|err| format!("decode sharded manifest failed: {err}"));
        #[cfg(test)]
        super::tests::record_classified_load(|work| work.decodes_finished += 1);
        result
    }

    #[cfg(test)]
    pub(super) fn encode_shard(envelope: &ShardedCacheEnvelope) -> Result<Vec<u8>, String> {
        super::encode_integrity_body(envelope, envelope.expected_digest()?)
    }

    pub(super) fn decode_shard(bytes: &[u8]) -> Result<ShardedCacheEnvelope, String> {
        #[cfg(test)]
        super::tests::record_classified_load(|work| work.decodes_started += 1);
        let result = serde_json::from_slice(bytes)
            .map_err(|err| format!("decode sharded cache file failed: {err}"));
        #[cfg(test)]
        super::tests::record_classified_load(|work| work.decodes_finished += 1);
        result
    }

    #[cfg(test)]
    pub(super) fn encode_counts(envelope: &CountCacheEnvelope) -> Result<Vec<u8>, String> {
        serde_json::to_vec(envelope).map_err(|err| format!("encode counts failed: {err}"))
    }

    #[cfg(test)]
    pub(super) fn decode_counts(bytes: &[u8]) -> Result<CountCacheEnvelope, String> {
        serde_json::from_slice(bytes).map_err(|err| format!("decode counts failed: {err}"))
    }

    #[cfg(test)]
    pub(super) fn encode_file_facts(envelope: &FileFactCacheEnvelope) -> Result<Vec<u8>, String> {
        let body = serde_json::to_vec(envelope)
            .map_err(|err| format!("encode file facts failed: {err}"))?;
        Ok(super::framed_file_fact_entry(&body))
    }

    pub(super) fn encode_file_facts_ref(
        envelope: &FileFactCacheEnvelopeRef<'_>,
    ) -> Result<Vec<u8>, String> {
        super::note_integrity_envelope();
        let body = serde_json::to_vec(envelope)
            .map_err(|err| format!("encode file facts failed: {err}"))?;
        let bytes = super::framed_file_fact_entry(&body);
        super::record_integrity_vec_len(bytes.len());
        Ok(bytes)
    }

    /// Decodes an entry and reports whether its framed digest matches the
    /// stored body bytes. The digest is checked over the bytes already read,
    /// never by re-serializing the decoded envelope (#9216). Callers judge the
    /// decoded identity first and the digest second, so an entry of another
    /// generation stays a miss whatever its digest.
    pub(super) fn decode_file_facts(bytes: &[u8]) -> Result<super::DecodedFileFacts, String> {
        let decode = |body: &[u8]| -> Result<FileFactCacheEnvelope, String> {
            serde_json::from_slice(body).map_err(|err| format!("decode file facts failed: {err}"))
        };
        if let Some((digest_matches, body)) = super::split_framed_file_fact_entry(bytes) {
            return Ok(super::DecodedFileFacts {
                envelope: decode(body)?,
                digest_matches,
            });
        }
        // An entry without the digest header (hand-written, or the embedded
        // digest form) keeps the re-serializing check, which only such an
        // entry ever pays.
        let envelope = decode(bytes)?;
        let digest_matches = envelope
            .expected_digest()
            .is_ok_and(|expected| envelope.payload_digest.as_deref() == Some(expected.as_str()));
        Ok(super::DecodedFileFacts {
            envelope,
            digest_matches,
        })
    }

    pub(super) fn encode_corpus_fingerprint(
        envelope: &CorpusFingerprintEnvelope,
    ) -> Result<Vec<u8>, String> {
        super::encode_integrity_body_compact(envelope, envelope.expected_digest()?)
    }

    pub(super) fn decode_corpus_fingerprint(
        bytes: &[u8],
    ) -> Result<CorpusFingerprintEnvelope, String> {
        serde_json::from_slice(bytes)
            .map_err(|err| format!("decode corpus fingerprint failed: {err}"))
    }
}

pub(crate) fn hash_str(s: &str) -> String {
    hash_bytes(s.as_bytes())
}

pub(crate) fn stable_input_hash(bytes: &[u8]) -> String {
    hash_bytes(bytes)
}

pub(crate) fn hash_bytes(bytes: &[u8]) -> String {
    format!("{:016x}", fnv1a_64(bytes))
}

/// Source-role inputs outside the discovered files' content hashes: linked
/// production roots and the resolved reach of explicit manifest-side libraries.
fn declared_root_identity(
    root: &Path,
    rust_config: &crate::config::RustLanguageConfig,
) -> Option<String> {
    let mut manifests = Vec::new();
    collect_named_workspace_files(root, root, "Cargo.toml", &mut manifests);
    let relative = |path: &Path| {
        path.strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let mut lines = BTreeSet::new();
    for (manifest, bytes) in manifests {
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let package_dir = match manifest.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => root.join(parent),
            _ => root.to_path_buf(),
        };
        if let Some(modules) =
            super::workspace::manifest_side_module_identity(root, &package_dir, text, rust_config)
        {
            // Preserve the old identity for every other layout.
            lines.insert(format!("manifest-side\t{}", relative(&manifest)));
            for module in modules {
                lines.insert(format!(
                    "module\t{}\t{}",
                    relative(&manifest),
                    relative(&module)
                ));
            }
        }
        for (file, dir) in super::workspace::linked_production_roots(root, &package_dir, text) {
            lines.insert(format!(
                "{}\t{}\t{}",
                relative(&manifest),
                relative(&file),
                relative(&dir)
            ));
        }
    }
    (!lines.is_empty()).then(|| hash_str(&lines.into_iter().collect::<Vec<_>>().join("\n")))
}

/// The in-tree values the cache key computes while it is built (#10166): the
/// Cargo manifests and language markers, the `.snap` listing, linked crate
/// roots, workspace symlinks, `Cargo.lock` and whether a workspace member lies
/// outside the root. [`Self::fold`] turns them into the checkout-path
/// independent workspace identity, so the producer pays no further workspace
/// walk and the identity describes the same bytes as the key.
pub(crate) struct PortableKeyInputs {
    manifests: String,
    snapshots: String,
    linked_roots: Option<String>,
    symlinks: Option<String>,
    lockfile: String,
    has_out_of_root_members: bool,
}

impl PortableKeyInputs {
    /// Read the same values the key reads, for a caller with no key in hand
    /// (the gate, which runs only on a machine-bound mismatch).
    fn read(root: &Path, rust_config: &crate::config::RustLanguageConfig) -> Self {
        Self {
            manifests: hash_workspace_manifests(root),
            snapshots: super::rust_snapshot_files::SnapshotListing::read(root).identity(),
            linked_roots: declared_root_identity(root, rust_config),
            symlinks: (!workspace_manifest_dir_prefixes(root).is_empty())
                .then(|| super::workspace::workspace_symlink_identity(root))
                .flatten(),
            lockfile: hash_named_workspace_files(root, "Cargo.lock"),
            has_out_of_root_members: super::classify::out_of_root_member_identity(root).is_some(),
        }
    }

    /// The checkout-path independent workspace identity (#10166), disclosed
    /// beside the machine-bound `workspace_manifests_hash` and never part of
    /// any cache key.
    ///
    /// What is hashed is only what the tree holds: the values this struct
    /// carries, the in-root `.cargo/config*` and `rust-toolchain*` bytes, and
    /// one boolean, the value of
    /// [`super::workspace::cargo_configuration_may_select_a_target`], which
    /// decides the native-host default test features. That boolean is the only
    /// machine-level fact folded in; computing it reads ancestor and Cargo-home
    /// configuration and `CARGO_BUILD_TARGET`, but those bytes and values are
    /// not hashed, so a producer and a gate that disagree on it never agree on
    /// the identity while byte-identical trees at different paths otherwise do.
    ///
    /// `None` (the route stays closed) when the tree cannot be described by
    /// itself: a member outside the root, an in-root manifest or Cargo
    /// configuration naming a path outside the root (#19616), a symlink that
    /// leaves the root or an
    /// incomplete symlink listing, an unreadable in-root configuration file, or
    /// a root whose Cargo inputs may come from a parent directory
    /// ([`super::workspace::root_depends_on_ancestor_cargo_inputs`], which
    /// consults the ancestor directories only to decide that withholding).
    pub(crate) fn fold(&self, root: &Path) -> Option<String> {
        self.fold_with(
            root,
            super::workspace::cargo_configuration_may_select_a_target(root),
        )
    }

    fn fold_with(&self, root: &Path, may_select_a_target: bool) -> Option<String> {
        if self.has_out_of_root_members
            || super::workspace::root_depends_on_ancestor_cargo_inputs(root)
            || names_a_path_outside_root(root)
        {
            return None;
        }
        let symlinks = match self.symlinks.as_deref() {
            None => "none",
            Some(identity) if identity == "incomplete" || identity.contains("\0out\0") => {
                return None;
            }
            Some(identity) => identity,
        };
        let configuration = super::workspace::in_root_configuration_identity(root)?;
        Some(hash_str(&format!(
            "portable-workspace-v2\nmay-select-a-target={may_select_a_target}\nmanifests={}\nlockfile={}\nsnapshots={}\nlinked-roots={}\nsymlinks={symlinks}\ncargo-configuration={configuration}",
            self.manifests,
            self.lockfile,
            self.snapshots,
            self.linked_roots.as_deref().unwrap_or_default(),
        )))
    }
}

/// #19616: whether an in-root Cargo manifest or in-root Cargo configuration
/// names a path that resolves outside `root`. Such a path (a `path`
/// dependency, a `[patch]`/`[replace]` path, a target path, `package.build`,
/// or a configuration `paths`/`directory`/`local-registry` value, or
/// a `file:` registry `index`/`registry` URL) brings sources the
/// portable identity never hashes, and at another checkout path it can name a
/// different crate entirely, so the identity is withheld (like an
/// out-of-root member). Any configuration `include` also withholds it: the
/// included file is neither scanned here nor hashed by the in-root
/// configuration identity. The check is lexical and fails closed: an absolute
/// path, a path that climbs above the root, or a manifest or configuration
/// file that cannot be read or parsed all count as leaving the root.
fn names_a_path_outside_root(root: &Path) -> bool {
    let mut manifests = Vec::new();
    collect_named_workspace_files(root, root, "Cargo.toml", &mut manifests);
    let manifest_leaves = manifests.iter().any(|(relative, bytes)| {
        let Some(table) = parse_toml_bytes(bytes) else {
            return true;
        };
        let directory = relative.parent().unwrap_or_else(|| Path::new(""));
        // `package.build` (a string, or an array of scripts) and
        // `package.workspace` (a member naming its workspace root) are paths
        // under keys of their own.
        let package_leaves = table.get("package").is_some_and(|package| {
            ["build", "workspace"]
                .iter()
                .any(|key| match package.get(*key) {
                    Some(toml::Value::String(path)) => relative_path_leaves_root(directory, path),
                    Some(toml::Value::Array(paths)) => paths.iter().any(|path| {
                        path.as_str()
                            .is_none_or(|path| relative_path_leaves_root(directory, path))
                    }),
                    _ => false,
                })
        });
        package_leaves || toml_paths_leave_root(&table, directory, &["path"])
    });
    if manifest_leaves {
        return true;
    }
    // Cargo resolves configuration `paths` and source directories against the
    // directory that holds `.cargo/` (the root itself). An `include` brings in
    // another configuration file that neither this scan nor the in-root
    // configuration identity reads, so any `include` withholds the identity.
    [".cargo/config", ".cargo/config.toml"].iter().any(|name| {
        let path = root.join(name);
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => true,
            Ok(_) => std::fs::read(&path)
                .ok()
                .and_then(|bytes| parse_toml_bytes(&bytes))
                .is_none_or(|table| {
                    table.contains_key("include")
                        || toml_paths_leave_root(
                            &table,
                            Path::new(""),
                            &["path", "paths", "directory", "local-registry"],
                        )
                        || toml_names_a_file_url(&table, &["index", "registry"])
                }),
        }
    })
}

fn parse_toml_bytes(bytes: &[u8]) -> Option<toml::Table> {
    std::str::from_utf8(bytes).ok()?.parse::<toml::Table>().ok()
}

/// Any string (or array-of-strings, or `{ path = .. }` table) value under one
/// of `keys`, at any depth of `table`, that resolves outside the root.
fn toml_paths_leave_root(table: &toml::Table, directory: &Path, keys: &[&str]) -> bool {
    fn value_leaves(value: &toml::Value, directory: &Path, keys: &[&str], keyed: bool) -> bool {
        match value {
            toml::Value::String(path) => keyed && relative_path_leaves_root(directory, path),
            toml::Value::Array(items) => items
                .iter()
                .any(|item| value_leaves(item, directory, keys, keyed)),
            // A `path` key inside a keyed value (`include = [{ path = .. }]`)
            // is read like the keyed value itself.
            toml::Value::Table(table) => table.iter().any(|(key, value)| {
                let keyed = keys.contains(&key.as_str()) || (keyed && key == "path");
                value_leaves(value, directory, keys, keyed)
            }),
            _ => false,
        }
    }
    table
        .iter()
        .any(|(key, value)| value_leaves(value, directory, keys, keys.contains(&key.as_str())))
}

/// Any string under one of `keys`, at any depth of `table`, that is a
/// `file:` URL (a registry index or source read from the filesystem). Its
/// target is an absolute path, so it always counts as outside the root.
fn toml_names_a_file_url(table: &toml::Table, keys: &[&str]) -> bool {
    table.iter().any(|(key, value)| match value {
        toml::Value::String(url) => {
            keys.contains(&key.as_str())
                && url.trim_start().to_ascii_lowercase().starts_with("file:")
        }
        toml::Value::Table(inner) => toml_names_a_file_url(inner, keys),
        _ => false,
    })
}

/// Lexically: `path`, read from root-relative `directory`, is absolute or
/// climbs above the root.
fn relative_path_leaves_root(directory: &Path, path: &str) -> bool {
    use std::path::Component;
    // A `\` is a separator on Windows only; read it as one everywhere, so a
    // manifest written on Windows withholds the same way on every host.
    let path = path.replace('\\', "/");
    // A path that starts with a drive letter and a colon is absolute or
    // drive-relative on Windows and a plain name on Unix; read it as leaving
    // everywhere.
    if matches!(path.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic()) {
        return true;
    }
    let mut depth = 0usize;
    for component in directory.components().chain(Path::new(&path).components()) {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => match depth.checked_sub(1) {
                Some(up) => depth = up,
                None => return true,
            },
            Component::RootDir | Component::Prefix(_) => return true,
        }
    }
    false
}

/// The identity read standalone, walking the workspace itself: the gate side,
/// which runs only after a machine-bound mismatch. The producer folds the
/// same value from the inputs its cache key already computed, and the two are
/// equal for the same tree (`producer_fold_equals_the_standalone_identity`).
pub(crate) fn portable_workspace_identity(
    root: &Path,
    rust_config: &crate::config::RustLanguageConfig,
) -> Option<String> {
    PortableKeyInputs::read(root, rust_config).fold(root)
}

fn hash_named_workspace_files(root: &Path, file_name: &str) -> String {
    workspace_named_file_identity(root, file_name)
        .unwrap_or_else(|| hash_str("<no matching workspace files>"))
}

/// Hash the adapter-owned workspace identities that can change analysis.
/// Cargo consumes manifest contents recursively. The Python inputs tracked
/// here are presence-only, exactly as no-config detection consumes them:
/// root marker files, root source presence, and detectable Python source below
/// root `src`/`tests` (presence booleans, never a per-file enumeration).
/// TypeScript no-config detection (`tsconfig.json`/`jsconfig.json` and
/// detectable TypeScript source below `src`/`tests`) binds the same way.
/// A package-led JavaScript root (#11336: root `package.json` plus detectable
/// JS/TS source at the root or below `src`/`test`/`tests`) also selects the
/// TypeScript adapter, so its effective detection result binds as one
/// `js_led_root=1` line, only when true. Roots where it is false keep their
/// prior identities byte-for-byte.
/// Content-only edits intentionally preserve this identity while creation
/// and deletion invalidate it. Generated files and excluded directories do
/// not participate: detection ignores them, so binding them would orphan
/// cache entries without any input change.
fn hash_workspace_manifests(root: &Path) -> String {
    let cargo_identity = hash_named_workspace_files(root, "Cargo.toml");
    let python_root_source = root_contains_detectable_python(root);
    let present_python_markers: Vec<&str> = PYTHON_PROJECT_MARKERS
        .iter()
        .copied()
        .filter(|marker| root.join(marker).is_file())
        .collect();
    let detectable_source_dirs: Vec<&str> = PYTHON_SOURCE_DIR_MARKERS
        .iter()
        .copied()
        .filter(|dir| source_dir_contains_detectable_python(root, dir))
        .collect();
    let present_typescript_markers: Vec<&str> = TYPESCRIPT_PROJECT_MARKERS
        .iter()
        .copied()
        .filter(|marker| root.join(marker).is_file())
        .collect();
    let detectable_typescript_dirs: Vec<&str> = TYPESCRIPT_SOURCE_DIR_MARKERS
        .iter()
        .copied()
        .filter(|dir| source_dir_contains_detectable_typescript(root, dir))
        .collect();
    let javascript_led_root = detect_javascript_led_root(root);
    if !python_root_source
        && present_python_markers.is_empty()
        && detectable_source_dirs.is_empty()
        && present_typescript_markers.is_empty()
        && detectable_typescript_dirs.is_empty()
        && !javascript_led_root
    {
        return cargo_identity;
    }

    let mut identity = format!("cargo={cargo_identity}\n");
    if python_root_source {
        identity.push_str("python_root_source=1\n");
    }
    for marker in present_python_markers {
        identity.push_str("python_marker=");
        identity.push_str(marker);
        identity.push('\n');
    }
    for dir in detectable_source_dirs {
        identity.push_str("python_source_dir=");
        identity.push_str(dir);
        identity.push('\n');
    }
    for marker in present_typescript_markers {
        identity.push_str("typescript_marker=");
        identity.push_str(marker);
        identity.push('\n');
    }
    for dir in detectable_typescript_dirs {
        identity.push_str("typescript_source_dir=");
        identity.push_str(dir);
        identity.push('\n');
    }
    if javascript_led_root {
        identity.push_str("js_led_root=1\n");
    }
    hash_str(&identity)
}

/// Return the deterministic identity of all matching workspace files.
///
/// LSP input identity uses the same path-and-content boundary as the seam
/// cache so a manifest or lockfile change cannot be treated as equivalent to
/// the previous analysis input. `None` means no matching workspace file was
/// found; unreadable files retain the seam-cache placeholder behavior.
pub(crate) fn workspace_named_file_identity(root: &Path, file_name: &str) -> Option<String> {
    let mut files = Vec::new();
    collect_named_workspace_files(root, root, file_name, &mut files);
    workspace_file_identity(files)
}

/// Return the Cargo manifest and lockfile identities with one workspace walk.
///
/// Refresh scheduling runs this on every analysis request. Keeping the two
/// identities on the same traversal avoids doubling blocking filesystem work
/// on the interactive path while preserving each per-name identity boundary.
pub(crate) fn workspace_named_file_identities(root: &Path) -> (Option<String>, Option<String>) {
    let mut files = [Vec::new(), Vec::new()];
    collect_named_workspace_files_by_name(root, root, &mut files);
    let [manifest_files, lockfile_files] = files;
    (
        workspace_file_identity(manifest_files),
        workspace_file_identity(lockfile_files),
    )
}

/// Fail-closed portable variant for the repo-exposure artifact input identity
/// (#2823). The collector strips the checkout root from each collected path
/// (falling back to the absolute spelling on a strip miss), so the ordinary
/// identity above is root-relative in practice but can silently reintroduce a
/// root-bound absolute path on a miss. This variant instead degrades the
/// whole identity to `None` when any collected path is still absolute after
/// collection — a `None` renders into the caller's canonical string as a
/// stable, root-independent placeholder, never as checkout-instance evidence.
///
/// `lockfile_scope` narrows the collected lockfiles before they are hashed
/// (the artifact identity keeps only Git-tracked lockfiles); manifests are
/// always hashed in full.
pub(crate) fn workspace_named_file_identities_relative(
    root: &Path,
    lockfile_scope: impl FnOnce(Vec<(PathBuf, Vec<u8>)>) -> Vec<(PathBuf, Vec<u8>)>,
) -> (Option<String>, Option<String>) {
    let mut files = [Vec::new(), Vec::new()];
    collect_named_workspace_files_by_name(root, root, &mut files);
    let [manifest_files, lockfile_files] = files;
    (
        workspace_file_identity_portable(manifest_files),
        workspace_file_identity_portable(lockfile_scope(lockfile_files)),
    )
}

/// Portable identity: collected paths must already be root-relative. A path
/// that is still absolute means the collector's root strip missed; fail
/// closed rather than hash the absolute — and therefore root-bound —
/// spelling into a supposedly portable identity.
fn workspace_file_identity_portable(files: Vec<(PathBuf, Vec<u8>)>) -> Option<String> {
    if files.iter().any(|(path, _)| path.is_absolute()) {
        return None;
    }
    workspace_file_identity(
        files
            .into_iter()
            .map(|(path, bytes)| (path, normalize_workspace_file_bytes(bytes)))
            .collect(),
    )
}

/// Cargo manifests and lockfiles are text inputs whose CRLF/LF spelling does
/// not change their semantic content. Normalize CRLF to LF only for the
/// portable artifact identity so equivalent checkouts do not diverge when a
/// Windows Git checkout applies `core.autocrlf`; preserve standalone CR so
/// invalid text cannot collide with a valid LF input.
fn normalize_workspace_file_bytes(bytes: Vec<u8>) -> Vec<u8> {
    let mut normalized = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'\r' {
            if bytes.get(index + 1) == Some(&b'\n') {
                index += 1;
                normalized.push(b'\n');
            } else {
                normalized.push(byte);
            }
        } else {
            normalized.push(byte);
        }
        index += 1;
    }
    normalized
}

fn workspace_file_identity(mut files: Vec<(PathBuf, Vec<u8>)>) -> Option<String> {
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let mut input = String::new();
    for (path, bytes) in files {
        input.push_str(&path.to_string_lossy().replace('\\', "/"));
        input.push('\0');
        input.push_str(&hash_bytes(&bytes));
        input.push('\n');
    }
    (!input.is_empty()).then(|| hash_str(&input))
}

/// Directories every workspace manifest/lockfile scan skips. Shared by the
/// content-collecting walks and the path-only inventory walk so the
/// discovered-manifest identities behind
/// [`workspace_manifest_dir_prefixes`] can never drift from the manifests
/// `workspace_graph_provenance` parsed.
const WORKSPACE_SCAN_SKIPPED_DIRS: [&str; 6] = [
    ".git",
    ".ripr",
    "target",
    "fixtures",
    ".direnv",
    "node_modules",
];

fn collect_named_workspace_files_by_name(
    root: &Path,
    directory: &Path,
    files: &mut [Vec<(PathBuf, Vec<u8>)>; 2],
) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            if WORKSPACE_SCAN_SKIPPED_DIRS.contains(&name) {
                continue;
            }
            collect_named_workspace_files_by_name(root, &path, files);
        } else if matches!(name, "Cargo.toml" | "Cargo.lock") {
            let index = usize::from(name == "Cargo.lock");
            let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            let bytes = read_workspace_input(&path, name == "Cargo.lock");
            files[index].push((relative, bytes));
        }
    }
}

/// Size bound for one workspace `Cargo.toml` read by the scans below: the same
/// bound the metadata TOML readers use, because the TOML parser amplifies its
/// input (#11563).
const MAX_WORKSPACE_MANIFEST_BYTES: u64 = crate::bounded_input::MAX_METADATA_TOML_BYTES;

/// Size bound for one workspace `Cargo.lock`, which is hashed but never parsed
/// here.
const MAX_WORKSPACE_LOCK_BYTES: u64 = 16 * 1024 * 1024;

/// Bytes of one workspace `Cargo.toml` or `Cargo.lock` found by the scans
/// below, for cache identity and path-dependency capture (#17494).
///
/// A symlink or any other non-regular entry is not followed: the analyzed tree
/// is untrusted, and a link to `/dev/zero` would exhaust memory while a link
/// to a file outside the root would put that file's bytes (or, through a TOML
/// parse error, one of its lines) into ripr's output. The analysis manifest
/// reader refuses the same entries (`committed_source::read_cargo_manifest`).
/// Each kind of refusal reads as its own fixed placeholder, so the identity
/// still changes when the entry does.
fn read_workspace_input(path: &Path, lock: bool) -> Vec<u8> {
    let limit = if lock {
        MAX_WORKSPACE_LOCK_BYTES
    } else {
        MAX_WORKSPACE_MANIFEST_BYTES
    };
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => crate::bounded_input::read_with_limit(path, limit)
            .unwrap_or_else(|_| b"<workspace input unreadable>".to_vec()),
        Ok(metadata) if metadata.file_type().is_symlink() => {
            b"<workspace input is a symbolic link>".to_vec()
        }
        Ok(_) => b"<workspace input is not a regular file>".to_vec(),
        Err(_) => b"<workspace input unreadable>".to_vec(),
    }
}

pub(super) fn collect_named_workspace_files(
    root: &Path,
    directory: &Path,
    file_name: &str,
    files: &mut Vec<(PathBuf, Vec<u8>)>,
) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            if WORKSPACE_SCAN_SKIPPED_DIRS.contains(&name) {
                continue;
            }
            collect_named_workspace_files(root, &path, file_name, files);
        } else if name == file_name {
            let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            let bytes = read_workspace_input(&path, name == "Cargo.lock");
            files.push((relative, bytes));
        }
    }
}

/// Directory prefixes (`/`-separated, trailing `/`, root manifest as the
/// empty prefix, sorted) of every Cargo.toml the workspace scan discovers.
/// Path-only: no manifest content is read. The #2970 diff-scope expansion
/// uses this real manifest inventory to attribute changed files that the
/// layout heuristics cannot place (custom Cargo target paths, #3616
/// review) to the nearest owning manifest directory.
pub(crate) fn workspace_manifest_dir_prefixes(root: &Path) -> Vec<String> {
    let mut prefixes = Vec::new();
    collect_manifest_dir_prefixes(root, root, &mut prefixes);
    prefixes.sort();
    prefixes.dedup();
    prefixes
}

fn collect_manifest_dir_prefixes(root: &Path, directory: &Path, prefixes: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            if WORKSPACE_SCAN_SKIPPED_DIRS.contains(&name) {
                continue;
            }
            collect_manifest_dir_prefixes(root, &path, prefixes);
        } else if name == "Cargo.toml" {
            let dir = path
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .strip_prefix(root)
                .unwrap_or_else(|_| Path::new(""))
                .to_string_lossy()
                .replace('\\', "/");
            prefixes.push(if dir.is_empty() {
                String::new()
            } else {
                format!("{dir}/")
            });
        }
    }
}

/// FNV-1a 64-bit. Same algorithm `seams::compute_seam_id` uses; chosen
/// for its dependency-free determinism across Rust releases.
pub(crate) fn fnv1a_64(bytes: &[u8]) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;
    let mut hash: u64 = FNV_OFFSET;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Best-effort temp-dir teardown for tests. The `io::Result` is matched
/// with `if let` so a `#[must_use]` cleanup failure is an explicit ignore,
/// not `let _ =`. Sibling `#[cfg(test)]` modules share this one helper.
#[cfg(test)]
fn ignore_remove_dir_all(path: &std::path::Path) {
    if let Ok(()) = std::fs::remove_dir_all(path) {}
}

/// Operationally different provider refusals require different classified
/// evidence: a capture failure must not retain missing-input recovery advice.
fn provider_cache_identity(
    identity: Result<Option<String>, super::workspace::MetadataProbeFailure>,
) -> String {
    match identity {
        Ok(Some(digest)) => digest,
        Ok(None) => "unverified".to_string(),
        Err(failure) => format!("unverified:{failure:?}"),
    }
}

#[cfg(test)]
mod failure_merge_tests;

#[cfg(test)]
mod portable_workspace_identity_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod generation_transition_tests;

/// #7047: after a successful file-fact store, prune sibling schema directories
/// that this build can never serve. Kept at the end of the file so the tests
/// stay away from open-PR hunks around the generation-pin table.
#[cfg(test)]
mod file_fact_stale_schema_prune_tests;

/// #7047: after a successful file-fact store, entries written by older builds
/// in the current schema directory are removed, keeping the current build and
/// the most recently written other builds.
#[cfg(test)]
mod file_fact_stale_build_prune_tests;
