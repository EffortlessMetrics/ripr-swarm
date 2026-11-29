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
/// `1.232`: the joined tree carries both `1.231` claims -- the import's fresh
/// number and #13037's bare-name return tail -- so it takes a fresh number
/// (#16016).
pub(crate) const CACHE_SCHEMA_VERSION: &str = "1.232";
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

/// `0.234`: same joined-tree rule as full `1.232` (#16016).
const SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION: &str = "0.234";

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

/// `0.234`: same joined-tree rule as full `1.232` (#16016).
pub(crate) const COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION: &str = "0.234";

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
pub(crate) const FILE_FACT_CACHE_SCHEMA_VERSION: &str = "1.71";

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
    /// `"limit_N"` for any positive limit (default or configured).
    /// Different limits produce different filenames, so a capped cache
    /// entry is never served for an unbounded run and vice-versa.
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

/// Bounded read of a classified-seam cache file (single entry, shard, or
/// manifest). The store never publishes a file above the encoded shard
/// ceiling, so a larger file on disk is corrupt, legacy, or hostile: the
/// bounded read fails instead of allocating it whole, and callers degrade
/// to `CorruptIgnored` rebuild. An unparseable ceiling env falls back to
/// the default ceiling rather than failing the load.
fn read_classified_cache_file(path: &Path) -> std::io::Result<Vec<u8>> {
    let ceiling = classified_seam_cache_encoded_shard_ceiling_bytes()
        .unwrap_or(CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES);
    crate::bounded_input::read_with_limit(path, ceiling as u64)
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
    pub(crate) workspace_root: &'a Path,
    pub(crate) cfg_features: Option<&'a str>,
    pub(crate) config_text: Option<&'a str>,
    pub(crate) test_intent_text: Option<&'a str>,
    pub(crate) suppressions_text: Option<&'a str>,
}

impl WorkspaceKeyContext<'_> {
    pub(crate) fn cache_key(&self, files_content_hash: String) -> RepoSeamCacheKey {
        let workspace_root_hash = hash_str(&self.workspace_root.to_string_lossy());

        // Encode the effective seam limit into the key so capped runs and
        // unbounded runs never share a cache file.
        // An invalid override (#4529) gets its own key, so it can never
        // read a cached unbounded run; the inventory refuses it before any
        // store.
        let seam_limit_key = match repo_exposure_seam_limit() {
            Ok(None) => "unlimited".to_string(),
            Ok(Some((n, _))) => format!("limit_{n}"),
            Err(_) => "invalid".to_string(),
        };

        let workspace_manifests_hash = hash_workspace_manifests(self.workspace_root);
        // Rule 7a is initially limited to a standalone owning package. A fresh
        // locked dependency/config receipt participates before every classified
        // cache lookup, so stale favorable results cannot survive replacement,
        // unavailable resolution or an ambient configuration change.
        let workspace_manifests_hash = if super::workspace::eligible_manifest(self.workspace_root) {
            let dependency = super::workspace::verified_anyhow_identity(self.workspace_root)
                .map_or_else(
                    || "unverified".to_string(),
                    |receipt| receipt.validation_digest,
                );
            hash_str(&format!(
                "{workspace_manifests_hash}:fallible-check:{dependency}"
            ))
        } else {
            workspace_manifests_hash
        };
        let workspace_manifests_hash = if super::workspace::eligible_json_root(self.workspace_root)
        {
            let identity = super::workspace::verified_json_identity(self.workspace_root)
                .map_or_else(
                    || "unverified".to_string(),
                    |receipt| receipt.validation_digest,
                );
            hash_str(&format!(
                "{workspace_manifests_hash}:literal-json:{identity}"
            ))
        } else {
            workspace_manifests_hash
        };
        let workspace_manifests_hash =
            if super::workspace::eligible_proptest_root(self.workspace_root) {
                let identity = proptest_cache_identity(
                    super::workspace::verified_proptest_identity_result(self.workspace_root)
                        .map(|identity| identity.map(|receipt| receipt.validation_digest)),
                );
                hash_str(&format!(
                    "{workspace_manifests_hash}:proptest-1.11-singleton:{identity}"
                ))
            } else {
                workspace_manifests_hash
            };
        // #12189 (before the Cargo identity, whose unavailable marker must stay
        // the key's suffix): a committed `.snap` file decides whether a file-backed
        // snapshot assertion can fail, so adding, deleting or (un)tracking
        // one must move the key. Existence and tracking are the inputs;
        // content is not.
        let workspace_manifests_hash = hash_str(&format!(
            "{workspace_manifests_hash}:rust-snapshot-files:{}",
            super::rust_snapshot_files::SnapshotListing::read(self.workspace_root).identity()
        ));
        // #15040 (also before the Cargo identity): a workspace member outside
        // the root is read by classification (its crate name and the trait
        // names it declares) but is never walked by discovery, so the corpus
        // content hash does not see it. Fold what is read into the key. A
        // workspace with every member below the root keeps its key.
        let workspace_manifests_hash =
            match super::classify::out_of_root_member_identity(self.workspace_root) {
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
        let workspace_manifests_hash = match linked_crate_root_identity(self.workspace_root) {
            Some(identity) => hash_str(&format!(
                "{workspace_manifests_hash}:linked-crate-roots:{identity}"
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

        RepoSeamCacheKey {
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
        }
    }
}

#[cfg(test)]
impl WorkspaceState<'_> {
    pub(crate) fn cache_key(&self) -> RepoSeamCacheKey {
        WorkspaceKeyContext {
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
            ctime: metadata.ctime(),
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

    /// Construct the separate compact-classified cache used by repo badge
    /// projection. It deliberately does not share entries with full repo
    /// exposure because compact evidence omits the large related-test payload.
    pub(crate) fn at_compact_classified(workspace_root: &Path) -> Self {
        Self::at_named(
            workspace_root,
            ClassifiedCacheFamily::CompactClassifiedSeams,
            COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION,
        )
    }

    /// Cheap cache-presence probe for invocation-time cost disclosure (#12505).
    pub(crate) fn seam_facts_cache_has_stored_entries(
        workspace_root: &Path,
        compact: bool,
    ) -> bool {
        let cache = if compact {
            Self::at_compact_classified(workspace_root)
        } else {
            Self::at(workspace_root)
        };
        cache.has_stored_entries()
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

    /// Look up classified seams by key. Returns the seams AND the cached
    /// `SeamLimitInfo` so the caller can surface correct `run_status` on
    /// a cache hit. `Miss` is returned for both "no file" and "different
    /// key"; `CorruptIgnored` carries a reason for logs.
    #[cfg(test)]
    pub(crate) fn load_classified_seams(
        &self,
        key: &RepoSeamCacheKey,
    ) -> CacheLoad<(Vec<ClassifiedSeam>, Option<CachedSeamLimitInfo>)> {
        match self.load_classified_seams_with_fallback(key) {
            CacheLoad::Hit((seams, limit_info, _)) => CacheLoad::Hit((seams, limit_info)),
            CacheLoad::Miss => CacheLoad::Miss,
            CacheLoad::CorruptIgnored { reason } => CacheLoad::CorruptIgnored { reason },
        }
    }

    pub(crate) fn load_classified_seams_with_fallback(
        &self,
        key: &RepoSeamCacheKey,
    ) -> CacheLoad<(
        Vec<ClassifiedSeam>,
        Option<CachedSeamLimitInfo>,
        Vec<PathBuf>,
    )> {
        if !key.is_reusable() {
            return CacheLoad::Miss;
        }
        if let Some(reason) = self.untrusted_base_reason() {
            return CacheLoad::CorruptIgnored {
                reason: reason.to_owned(),
            };
        }
        match self.load_single_classified_seams(key) {
            CacheLoad::Miss => self.load_sharded_classified_seams(key),
            other => other,
        }
    }

    fn load_single_classified_seams(
        &self,
        key: &RepoSeamCacheKey,
    ) -> CacheLoad<(
        Vec<ClassifiedSeam>,
        Option<CachedSeamLimitInfo>,
        Vec<PathBuf>,
    )> {
        let path = self.entry_path(key);
        let bytes = match read_classified_cache_file(&path) {
            Ok(b) => b,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return CacheLoad::Miss,
            Err(err) => {
                return corrupt_entry(&path, format!("read failed: {err}"));
            }
        };
        match codec::decode(&bytes) {
            Ok(envelope) => {
                if envelope.matches_key(key) {
                    if let Err(reason) = envelope.validate_integrity() {
                        return corrupt_entry(&path, reason);
                    }
                    CacheLoad::Hit((
                        envelope.classified_seams,
                        envelope.seam_limit_info,
                        envelope.lexical_fallback_files,
                    ))
                } else {
                    // Key collision is unlikely (16-char FNV file
                    // names + 12 fields hashed in), but possible. Treat
                    // as miss without failing analysis.
                    CacheLoad::Miss
                }
            }
            Err(reason) => corrupt_entry(&path, reason),
        }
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
    ) -> CacheLoad<(
        Vec<ClassifiedSeam>,
        Option<CachedSeamLimitInfo>,
        Vec<PathBuf>,
    )> {
        let manifest_path = self.sharded_manifest_path(key);
        let bytes = match read_classified_cache_file(&manifest_path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return CacheLoad::Miss,
            Err(err) => {
                return CacheLoad::CorruptIgnored {
                    reason: format!("read sharded manifest failed: {err}"),
                };
            }
        };
        let manifest = match codec::decode_sharded_manifest(&bytes) {
            Ok(manifest) => manifest,
            Err(reason) => return CacheLoad::CorruptIgnored { reason },
        };
        if !manifest.matches_key(key) {
            return CacheLoad::Miss;
        }
        if let Err(reason) = manifest.validate_integrity() {
            return corrupt_entry(&manifest_path, reason);
        }
        if manifest.shards.is_empty() && manifest.total_seams != 0 {
            return CacheLoad::CorruptIgnored {
                reason: "sharded manifest has no shards for non-empty seam payload".to_string(),
            };
        }
        if manifest.shard_count != manifest.shards.len() {
            return CacheLoad::CorruptIgnored {
                reason: format!(
                    "sharded manifest expected {} shards but listed {}",
                    manifest.shard_count,
                    manifest.shards.len()
                ),
            };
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
                return CacheLoad::CorruptIgnored {
                    reason: format!(
                        "sharded manifest per-shard counts overflow the declared total {}",
                        manifest.total_seams
                    ),
                };
            }
        };
        if shard_list_seams != manifest.total_seams {
            return CacheLoad::CorruptIgnored {
                reason: format!(
                    "sharded manifest declared {} seams but shard list sums to {}",
                    manifest.total_seams, shard_list_seams
                ),
            };
        }

        let mut seams = Vec::with_capacity(manifest.total_seams);
        let mut shared_grips = SharedGrips::default();
        for (index, shard) in manifest.shards.iter().enumerate() {
            if shard.index != index {
                return CacheLoad::CorruptIgnored {
                    reason: format!(
                        "sharded manifest index mismatch at position {index}: {}",
                        shard.index
                    ),
                };
            }
            let shard_path =
                match resolve_sharded_cache_file(&self.sharded_entry_dir(key), &shard.file) {
                    Ok(path) => path,
                    Err(reason) => return CacheLoad::CorruptIgnored { reason },
                };
            let bytes = match read_classified_cache_file(&shard_path) {
                Ok(bytes) => bytes,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    return CacheLoad::CorruptIgnored {
                        reason: format!("missing sharded cache file {}", shard_path.display()),
                    };
                }
                Err(err) => {
                    return CacheLoad::CorruptIgnored {
                        reason: format!("read sharded cache file failed: {err}"),
                    };
                }
            };
            let envelope = match codec::decode_shard(&bytes) {
                Ok(envelope) => envelope,
                Err(reason) => return corrupt_entry(&shard_path, reason),
            };
            if !envelope.matches_key(key) {
                return CacheLoad::CorruptIgnored {
                    reason: format!("sharded cache key mismatch in {}", shard.file),
                };
            }
            if let Err(reason) = envelope.validate_integrity() {
                return corrupt_entry(&shard_path, reason);
            }
            if envelope.sharded_cache_schema_version != manifest.sharded_cache_schema_version
                || envelope.shard_index != shard.index
                || envelope.shard_count != manifest.shard_count
            {
                return CacheLoad::CorruptIgnored {
                    reason: format!("sharded cache metadata mismatch in {}", shard.file),
                };
            }
            if envelope.classified_seams.len() != shard.seams {
                return CacheLoad::CorruptIgnored {
                    reason: format!(
                        "sharded cache file {} carried {} seams but manifest expected {}",
                        shard.file,
                        envelope.classified_seams.len(),
                        shard.seams
                    ),
                };
            }
            let mut shard_seams = envelope.classified_seams;
            share_grips_across_shards(&mut shard_seams, &mut shared_grips);
            seams.extend(shard_seams);
        }
        if seams.len() != manifest.total_seams {
            return CacheLoad::CorruptIgnored {
                reason: format!(
                    "sharded cache loaded {} seams but manifest expected {}",
                    seams.len(),
                    manifest.total_seams
                ),
            };
        }
        CacheLoad::Hit((
            seams,
            manifest.seam_limit_info,
            manifest.lexical_fallback_files,
        ))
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
    static INTEGRITY_HASH_UPDATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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

#[derive(serde::Serialize)]
struct ChecksummedBody<'a, T> {
    #[serde(flatten)]
    body: &'a T,
    payload_digest: String,
}

fn encode_checksummed_pretty_to_writer<T: serde::Serialize, W: std::io::Write>(
    body: &T,
    payload_digest: String,
    writer: W,
) -> Result<(), String> {
    serde_json::to_writer_pretty(
        writer,
        &ChecksummedBody {
            body,
            payload_digest,
        },
    )
    .map_err(|err| format!("encode checksummed cache body failed: {err}"))
}

/// Unkeyed checksum integrity does not authenticate a writer who can recompute the digest.
pub(crate) fn semantic_body_digest<T: serde::Serialize>(
    domain: &str,
    body: &T,
) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    // The serializer streams into SHA-256: warm admission never retains a second body.
    struct ChecksumWriter(Sha256);
    impl std::io::Write for ChecksumWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.update(bytes);
            #[cfg(test)]
            INTEGRITY_HASH_UPDATES.with(|count| count.set(count.get().saturating_add(1)));
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = ChecksumWriter(Sha256::new());
    writer.0.update(domain.as_bytes());
    writer.0.update([0]);
    // Coalesce tiny serializer fragments before SHA updates. Scratch stays
    // fixed-size; draining before finalization preserves every trailing byte.
    let mut writer = std::io::BufWriter::with_capacity(8 * 1024, writer);
    serde_json::to_writer(&mut writer, body)
        .map_err(|err| format!("encode integrity body failed: {err}"))?;
    let writer = writer
        .into_inner()
        .map_err(|err| format!("encode integrity body failed: {err}"))?;
    #[cfg(test)]
    INTEGRITY_WORK.with(|work| {
        let (hashes, bodies, envelopes) = work.get();
        work.set((
            hashes.saturating_add(1),
            bodies.saturating_add(1),
            envelopes,
        ));
    });
    Ok(format!("sha256:{:x}", writer.0.finalize()))
}
/// Digest of an already-serialized body. Byte-identical to
/// [`semantic_body_digest`] of the value that produced `bytes` when `bytes`
/// is that value's compact serialization, so a reader can verify integrity
/// over the stored bytes it already read instead of re-serializing the
/// decoded body on every warm read.
pub(crate) fn semantic_digest_for_bytes(domain: &str, bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(domain.as_bytes());
    hasher.update([0]);
    hasher.update(bytes);
    format!("sha256:{:x}", hasher.finalize())
}

#[cfg(test)]
pub(crate) fn encode_integrity_body<T: serde::Serialize>(
    body: &T,
    payload_digest: String,
) -> Result<Vec<u8>, String> {
    note_integrity_envelope();
    let mut bytes = Vec::new();
    encode_checksummed_pretty_to_writer(body, payload_digest, &mut bytes)?;
    record_integrity_vec_len(bytes.len());
    Ok(bytes)
}
/// Compact integrity-body encoder without pretty-printing, for envelopes large
/// enough that indentation would dominate their size (the Python per-file
/// fact store, #10914, and Rust file facts, #9216). Decoding and the digest
/// are unchanged.
pub(crate) fn encode_integrity_body_compact<T: serde::Serialize>(
    body: &T,
    payload_digest: String,
) -> Result<Vec<u8>, String> {
    note_integrity_envelope();
    let bytes = serde_json::to_vec(&ChecksummedBody {
        body,
        payload_digest,
    })
    .map_err(|err| format!("encode checksummed cache body failed: {err}"))?;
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
        serde_json::from_slice(bytes).map_err(|err| format!("decode failed: {err}"))
    }

    #[cfg(test)]
    pub(super) fn encode_sharded_manifest(
        manifest: &ShardedCacheManifest,
    ) -> Result<Vec<u8>, String> {
        super::encode_integrity_body(manifest, manifest.expected_digest()?)
    }

    pub(super) fn decode_sharded_manifest(bytes: &[u8]) -> Result<ShardedCacheManifest, String> {
        serde_json::from_slice(bytes)
            .map_err(|err| format!("decode sharded manifest failed: {err}"))
    }

    #[cfg(test)]
    pub(super) fn encode_shard(envelope: &ShardedCacheEnvelope) -> Result<Vec<u8>, String> {
        super::encode_integrity_body(envelope, envelope.expected_digest()?)
    }

    pub(super) fn decode_shard(bytes: &[u8]) -> Result<ShardedCacheEnvelope, String> {
        serde_json::from_slice(bytes)
            .map_err(|err| format!("decode sharded cache file failed: {err}"))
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

/// Where every symlinked production root the workspace's manifests build
/// lands, root-relative, or `None` when no built root is reached through a
/// link (#16045 review).
fn linked_crate_root_identity(root: &Path) -> Option<String> {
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
            let bytes =
                std::fs::read(&path).unwrap_or_else(|_| b"<workspace input unreadable>".to_vec());
            files[index].push((relative, bytes));
        }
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
            let bytes =
                std::fs::read(&path).unwrap_or_else(|_| b"<workspace input unreadable>".to_vec());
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
fn proptest_cache_identity(
    identity: Result<Option<String>, super::workspace::MetadataProbeFailure>,
) -> String {
    match identity {
        Ok(Some(digest)) => digest,
        Ok(None) => "unverified".to_string(),
        Err(failure) => format!("unverified:{failure:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::seam_classification::ClassifiedSeam;
    use crate::analysis::seams::{
        ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
    };
    use crate::analysis::test_grip_evidence::TestGripEvidence;
    use crate::domain::{Confidence, StageEvidence, StageState};
    use std::path::PathBuf;

    #[test]
    fn property_cache_identity_separates_operational_failure_recovery() {
        use crate::analysis::workspace::MetadataProbeFailure;
        let missing =
            proptest_cache_identity(Err(MetadataProbeFailure::UnsuccessfulExit(Some(101))));
        let capture = proptest_cache_identity(Err(MetadataProbeFailure::CaptureCreate(
            std::io::ErrorKind::NotFound,
        )));
        assert_ne!(missing, capture);
        assert_ne!(missing, proptest_cache_identity(Ok(None)));
        assert_ne!(
            missing,
            proptest_cache_identity(Ok(Some("verified-generation".into())))
        );
        assert_eq!(
            missing,
            proptest_cache_identity(Err(MetadataProbeFailure::UnsuccessfulExit(Some(101))))
        );
    }

    #[test]
    fn folding_file_fact_key_digests_matches_folding_bytes() {
        // Includes a Windows separator and non-UTF-8 bytes, the two inputs
        // `push` normalizes or hashes rather than copying.
        let files: [(PathBuf, &[u8]); 3] = [
            (PathBuf::from("src/a.rs"), b"pub fn a() {}\n"),
            (PathBuf::from("src\\b.rs"), b"// \xff\xfe\n"),
            (PathBuf::from("tests/c.rs"), b""),
        ];
        let mut from_bytes = FilesContentHashBuilder::new();
        let mut from_keys = FilesContentHashBuilder::new();
        for (path, bytes) in &files {
            from_bytes.push(path, bytes);
            from_keys.push_digest(path, RepoFileFactCacheKey::new(path, bytes).content_hash());
        }
        let expected = from_bytes.finish();
        assert_eq!(from_keys.finish(), expected);
        let loaded: Vec<(PathBuf, Vec<u8>)> = files
            .iter()
            .map(|(path, bytes)| (path.clone(), bytes.to_vec()))
            .collect();
        assert_eq!(files_content_hash(&loaded), expected);

        // A different byte in one file must change the folded digest.
        let mut edited = FilesContentHashBuilder::new();
        for (path, bytes) in &files {
            let bytes: &[u8] = if path.ends_with("a.rs") {
                b"pub fn a() { }\n"
            } else {
                bytes
            };
            edited.push_digest(path, RepoFileFactCacheKey::new(path, bytes).content_hash());
        }
        assert_ne!(edited.finish(), expected);
    }

    #[test]
    fn file_fact_key_unifies_path_spellings_of_one_file() -> Result<(), String> {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        // #13887: one file must keep one cache identity across the path
        // spellings different callers produce (native separator, forward
        // slash, `./` prefix; on Windows also case and verbatim prefix).
        let scratch = integrity_scratch("key-path-spelling")?;
        let cache = RepoFileFactCache::at_dir(scratch.0.clone());
        let source = "#[path = \"other.rs\"]\nmod other;\npub fn f(x: u32) -> u32 { x + 1 }\n#[test]\nfn changes_f() { assert_eq!(f(1), 2); }\n";
        let facts = RaRustSyntaxAdapter.summarize_file(Path::new("./src/lib.rs"), source)?;
        let assert_requested_identity = |loaded: &FileFacts, path: &Path| {
            assert_eq!(loaded.path, path);
            assert_eq!(loaded.tests.len(), 1);
            for function in &loaded.functions {
                assert_eq!(function.file, path);
                assert_eq!(
                    function.id.0,
                    format!(
                        "{}::{}",
                        crate::analysis::stable_path_text(path),
                        function.name
                    )
                );
            }
            for test in &loaded.tests {
                assert_eq!(test.file, path);
            }
            assert_eq!(loaded.module_declarations, facts.module_declarations);
        };
        let stored = RepoFileFactCacheKey::new(Path::new("./src/lib.rs"), source.as_bytes());
        cache.store_file_facts(&stored, &facts)?;
        for spelling in ["src/lib.rs", "./src/lib.rs"] {
            let key = RepoFileFactCacheKey::new(Path::new(spelling), source.as_bytes());
            match cache.load_file_facts_for_path(&key, Path::new(spelling)) {
                // A hit serves all file-local identities under the caller's
                // requested spelling, not the stored producer's spelling.
                CacheLoad::Hit(loaded) => {
                    assert_requested_identity(&loaded, Path::new(spelling));
                }
                other => {
                    return Err(format!("spelling {spelling} must hit: {other:?}"));
                }
            }
            assert!(
                cache.known_file_paths().contains(Path::new(spelling)),
                "known paths must recognize spelling {spelling}"
            );
        }
        // On Windows the native separator spelling is the same file; on Unix
        // a backslash is an ordinary filename character and stays distinct.
        #[cfg(windows)]
        {
            let key = RepoFileFactCacheKey::new(Path::new(r"src\lib.rs"), source.as_bytes());
            assert!(
                matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)),
                "windows separator spelling must hit the stored entry"
            );
            // Facts summarized under the backslash spelling are served under
            // the canonical identity path.
            let backslash_facts =
                RaRustSyntaxAdapter.summarize_file(Path::new(r"src\other.rs"), source)?;
            let backslash_key =
                RepoFileFactCacheKey::new(Path::new(r"src\other.rs"), source.as_bytes());
            cache.store_file_facts(&backslash_key, &backslash_facts)?;
            let canonical = RepoFileFactCacheKey::new(Path::new("src/other.rs"), source.as_bytes());
            match cache.load_file_facts_for_path(&canonical, Path::new("src/other.rs")) {
                CacheLoad::Hit(loaded) => {
                    assert_requested_identity(&loaded, Path::new("src/other.rs"));
                }
                other => return Err(format!("canonical spelling must hit: {other:?}")),
            }
        }
        #[cfg(not(windows))]
        {
            let key = RepoFileFactCacheKey::new(Path::new(r"src\lib.rs"), source.as_bytes());
            assert!(
                matches!(cache.load_file_facts(&key), CacheLoad::Miss),
                "unix backslash spelling is a distinct file and must miss"
            );
        }
        // Windows filesystems are case-insensitive and canonicalized forms
        // carry a verbatim prefix; both spellings name the same file.
        #[cfg(windows)]
        for spelling in [r"Src\Lib.rs", "SRC/LIB.RS"] {
            let key = RepoFileFactCacheKey::new(Path::new(spelling), source.as_bytes());
            assert!(
                matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)),
                "windows spelling {spelling} must hit the stored entry"
            );
        }
        #[cfg(windows)]
        {
            // Built from components so the test carries no absolute machine
            // path literal (check-local-context).
            let abs_path = PathBuf::from(format!("{}:/", 'C'))
                .join("repo")
                .join("src")
                .join("lib.rs");
            let abs = RepoFileFactCacheKey::new(&abs_path, source.as_bytes());
            cache.store_file_facts(&abs, &facts)?;
            let verbatim_path = PathBuf::from(format!(r"\\?\{}", abs_path.display()));
            let verbatim = RepoFileFactCacheKey::new(&verbatim_path, source.as_bytes());
            assert!(
                matches!(cache.load_file_facts(&verbatim), CacheLoad::Hit(_)),
                "verbatim spelling must hit the plain absolute entry"
            );
        }
        // Distinct files and distinct content keep distinct identities.
        #[cfg(not(windows))]
        {
            let case_variant =
                RepoFileFactCacheKey::new(Path::new("Src/Lib.rs"), source.as_bytes());
            assert!(
                matches!(cache.load_file_facts(&case_variant), CacheLoad::Miss),
                "case-sensitive filesystems keep case-distinct files apart"
            );
        }
        let other_path = RepoFileFactCacheKey::new(Path::new("src/another.rs"), source.as_bytes());
        assert!(matches!(
            cache.load_file_facts(&other_path),
            CacheLoad::Miss
        ));
        assert!(matches!(
            cache.load_file_facts_for_path(&stored, Path::new("src/another.rs")),
            CacheLoad::Miss
        ));
        let other_content = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"pub fn f() {}\n");
        assert!(matches!(
            cache.load_file_facts(&other_content),
            CacheLoad::Miss
        ));
        Ok(())
    }

    #[test]
    fn producer_directories_match_the_maintenance_inventory() -> Result<(), String> {
        let root = Path::new("/workspace");
        let base = cache_base_dir(root);
        let full = RepoSeamFactCache::at(root);
        let compact = RepoSeamFactCache::at_compact_classified(root);
        let corpus = RepoCorpusFingerprintCache::at(root);
        let files = RepoFileFactCache::at(root);
        #[cfg(feature = "lang-typescript")]
        let ts_facts = TypeScriptFileFactStore::at(root);
        #[cfg(feature = "lang-python")]
        let py_facts = PythonFileFactStore::at(root);
        let scans = RepoModuleTreeScanCache::at(root);
        let counts = RepoSeamCountCache::at(root);
        let scoped = RepoScopedInventoryCache::at(root);
        let mut produced: Vec<&std::path::Path> = vec![
            &full.dir,
            &full.sharded_dir,
            &compact.dir,
            &compact.sharded_dir,
            &corpus.dir,
            &files.dir,
        ];
        #[cfg(feature = "lang-typescript")]
        produced.push(ts_facts.dir_path());
        #[cfg(feature = "lang-python")]
        produced.push(py_facts.dir_path());
        produced.extend([&scans.dir, &counts.dir, &scoped.dir].map(PathBuf::as_path));
        let actual: BTreeSet<_> = produced
            .into_iter()
            .map(|path| {
                path.strip_prefix(&base)
                    .map_err(|error| format!("producer stays under cache root: {error}"))?
                    .components()
                    .next()
                    .ok_or_else(|| "producer has no layer".to_string())?
                    .as_os_str()
                    .to_str()
                    .ok_or_else(|| "layer is not UTF-8".to_string())
            })
            .collect::<Result<_, _>>()?;
        // The TypeScript and Python layers stay registered without their
        // features (the `cache clear` leftover convention, same as
        // `SeamCounts`), but no producer runs to produce them, so a build
        // without the feature cannot claim they were produced.
        let expected: BTreeSet<_> = cache_layer_names()
            .iter()
            .copied()
            .filter(|name| cfg!(feature = "lang-typescript") || *name != "typescript-file-facts")
            .filter(|name| cfg!(feature = "lang-python") || *name != "python-file-facts")
            .collect();
        assert_eq!(
            actual, expected,
            "every produced layer must be maintainable"
        );
        let registered: BTreeSet<_> = cache_layer_names().iter().copied().collect();
        assert_eq!(
            registered.len(),
            cache_layer_names().len(),
            "duplicate layer name"
        );
        Ok(())
    }

    /// xtask's cache report recognizes shard sets by the `-sharded` suffix
    /// on the layer name, so the registry must keep that suffix bound to
    /// exactly the sharded half of each classified family.
    #[test]
    fn sharded_layers_carry_the_suffix_cache_maintenance_reads() {
        let families = [
            ClassifiedCacheFamily::SeamFacts,
            ClassifiedCacheFamily::CompactClassifiedSeams,
        ];
        let mut sharded = BTreeSet::new();
        for family in families {
            let (layer, sharded_layer) = family.layers();
            assert_eq!(
                sharded_layer.name(),
                format!("{}-sharded", layer.name()),
                "sharded layer must be its family name plus `-sharded`"
            );
            sharded.insert(sharded_layer.name());
        }
        let suffixed: BTreeSet<_> = cache_layer_names()
            .iter()
            .copied()
            .filter(|name| name.ends_with("-sharded"))
            .collect();
        assert_eq!(
            suffixed, sharded,
            "only sharded layers may carry the `-sharded` suffix"
        );
    }

    #[test]
    fn producer_cannot_bypass_the_registered_layer_path() {
        let source = include_str!("seam_cache.rs");
        let production = source
            .split_once("#[cfg(test)]\nmod tests {")
            .map(|(production, _)| production)
            .unwrap_or(source);
        // One definition and one call in cache_layer_dir. A new producer that
        // calls cache_base_dir directly would skip the shared inventory.
        assert_eq!(
            production.matches("cache_base_dir(").count(),
            2,
            "cache producers must construct direct children through cache_layer_dir"
        );
    }

    /// Cache-bump pin: composed source roles change every cached
    /// derivation that embeds them (#3533), and trial evidence parity
    /// changes classified-seam content for registered-harness workspaces
    /// (#3603). Each version here was bumped on purpose; a future change
    /// must move these pins in the same PR as its semantic change so no
    /// warm cache serves stale roles.
    #[test]
    fn schema_versions_pin_the_role_composition_generation() {
        // 0.9 -> 1.0: comment/string masking changed the extracted
        // FileFacts.calls/literals content (#3633 review). Still no bump
        // for the harness registry itself: it re-applies after the
        // file-fact cache loads, so #3636 cannot be bypassed by a warm
        // file-fact hit.
        // 1.0 -> 1.1: the guarded-Result-match oracle (#3709) changed the
        // extracted FileFacts assertions vocabulary (new
        // `guarded_result_match` kind and statement suppression), so a
        // warm pre-extension file-fact hit cannot reuse the old oracle
        // semantics.
        // 1.1 -> 1.2: the guarded-Result-match grammar gained the
        // guarded-routing form (guarded accept arm + loud catch-all, no
        // `Ok` arm), changing both which statements are suppressed from
        // the generic joiners and which oracle facts are emitted. A warm
        // 1.1 hit demonstrably replays the pre-routing classification
        // (observed on a real fixture during #3709), so the generation
        // moves again.
        // 1.2 -> 1.3: the #3731 review fixes changed the guarded grammar
        // again (bounded depth-0 terminal-arm grammar, first-comma
        // `matches!` pattern slice, bare-scrutinee shadow gate), so a
        // warm pre-fix 1.2 hit would serve conditional-failure matches
        // and message-sliced pins as live oracle facts.
        // 1.3 -> 1.4: the #3731 review round-4 fixes change which guarded
        // oracles exist again (successful exits stop terminating arms; a
        // downcast pin requires the cast's own observed result, with
        // expect/unwrap as observers), so a warm pre-fix 1.3 hit would
        // serve successful-exit and unobserved-downcast oracles as live
        // facts.
        // 1.4 -> 1.5: the #3731 review round-5 fixes change which guarded
        // oracles exist again (binding-rooted guard-equality pins,
        // first-control-transfer termination, every-arm pin collection),
        // so a warm pre-fix 1.4 hit would serve unrelated-guard pins,
        // successful-transfer arms, and single-pin texts as live facts.
        // 1.5 -> 1.6: the #3731 review round-6 fixes change which guarded
        // oracles exist again (divergence-participating body pins,
        // escape-free if-form termination, per-pin truncation with an
        // untruncated join), so a warm pre-fix 1.5 hit would serve
        // dead-computation pins, escape-path arms, and overall-truncated
        // pin lists as live facts.
        // 1.6 -> 1.7: the guarded facts gain the Ok-arm observation
        // decision (RIPR-SPEC-0175), so a warm pre-bump hit would serve
        // routing-form and payload-ignoring facts without the decision as
        // live facts.
        // 1.7 -> 1.8: the parser-backed shadow facts (#3727 Slice A,
        // RIPR-SPEC-0175) — `nested_fn_names`/`let_bindings` on
        // `FunctionFact`/`TestFact` plus the flag-law shadow-authority
        // switch in both consumers. A warm pre-bump hit would serve
        // parser-backed files without the fact fields, and the flag law
        // reads empty facts on those files as real "no shadow" — silently
        // retiring the lexical scanners' defeats.
        // 1.8 -> 1.9: the Rust nesting budget moves over-deep sources to
        // lexical fallback, so a warm pre-bump parser-backed hit must miss.
        // 1.11 -> 1.12: impl_attrs carries the cross-language FFI marker.
        // 1.12 -> 1.13: impl_context records the function's impl self type (#4558).
        // 1.13 -> 1.14: `FunctionFact` gains the parser's item container
        // (#4478); a warm pre-bump hit would read every owner as `Unknown`.
        // 1.20 -> 1.21: bodies and shape text are spans into `source`
        // (#5415 step 2); bare-string predecessor bodies must not replay.
        // 1.23: combine span wire with the independent #5713 1.21/1.22
        // discarded matcher refusal and consumed terminal guard facts.
        // 1.24: balanced terminal guards and actual first-failure refusal.
        // 1.21 -> 1.22: file-level `calls` are derived, not stored
        // (#5415 step 3); legacy payloads carry a dead copy.
        // 1.28: combine #5713/#6701 facts with #6820 derived file calls.
        // 1.28 -> 1.29: probe shapes gain the parser-owned end byte (#5336).
        // 1.29 -> 1.30: Rust 2021 parse fallback and char/byte literal
        // facts (#5359).
        // 1.30 -> 1.31: the #6673 asserted-Err guarded-match form.
        // 1.31 -> 1.32: compact module item scopes for helper crediting (#5363).
        // 1.32 -> 1.33: stored trusted-macro binding candidates (#5363).
        // 1.33 -> 1.34: consumed-call shape flag (#6677).
        // 1.34 -> 1.36: inline expect-test oracles and trusted `expect`
        // (#6578); 1.35 is allocated to #7828.
        // 1.36 -> 1.37: combine expect-test facts and JSON binding candidates.
        // 1.38 -> 1.39: accepted-Err guarded-match form (RIPR-SPEC-0175).
        // 1.39 -> 1.40: field-assignment probe shapes (RIPR-SPEC-0228).
        // 1.40 -> 1.41: trusted `expect_file` binding candidates (#6578).
        // 1.41 -> 1.42: macro-body binding candidates (#5991).
        // 1.43 -> 1.44: `extern crate x as std` binding candidates (#8388).
        // 1.44 -> 1.45: never-executed oracle statements dropped (#7638).
        // 1.45 -> 1.46: typed function-pointer alias facts (#9478).
        // 1.46 -> 1.47: `cfg_attr(<known-true>, test)` marks a test (#9442).
        // 1.47 -> 1.48: arrow-row oracles (RIPR-SPEC-0231 rule 9, #9619).
        // 1.48 -> 1.49: call-in-term accumulator probe (RIPR-SPEC-0360, #9478).
        // 1.49 -> 1.50: arrow row inputs substituted (RIPR-SPEC-0231 rule 9, #10797).
        // 1.55 -> 1.56: path-value `.map(owner)` synthetic call facts (#9478).
        // 1.56 -> 1.57: Verus guard facts on file facts (#10747).
        // 1.57 -> 1.58: positive Err-enclosing allowlist (#12474).
        // 1.58 -> 1.59: file-fact keys carry the normalized path spelling (#13887).
        // 1.59 -> 1.60: tail if/else branch values probed as return_value (#14385).
        // 1.60 -> 1.61: digest-framed entries verified over stored bytes (#9216).
        // 1.62 -> 1.63: unit tail statement blocks are not return values (#15459).
        // 1.63 -> 1.64: `env`/`option_env` binding candidates (#14116).
        // 1.64 -> 1.65: `include_bytes`/`include_str` binding candidates (#14116).
        // 1.65 -> 1.66: item-position `include!` binds any name (#16060).
        // 1.66 -> 1.67: grouped `self` import binding `serde_json` (#10357).
        // 1.67 -> 1.68: `anyhow` binding candidates (#10357).
        // 1.68 -> 1.69: item macros naming `serde_json` (#16388).
        // 1.69 -> 1.70: property macro binding-only identifiers (#10864).
        // 1.70 -> 1.71: expect-test fallback assertions require their receiver (#7878).
        assert_eq!(FILE_FACT_CACHE_SCHEMA_VERSION, "1.71");
        // 1.4 -> 1.5: metadata-sourced harness validation (#3634) flips
        // verdicts for workspaces the manifest emulation approximated.
        // 1.5 -> 1.6: the #3636 reachability authority excludes
        // unreachable harness trial constructions from the
        // executable-test denominator.
        // 1.6 -> 1.7 / 1.7 -> 1.8 / 1.8 -> 1.9 / 1.9 -> 1.10: the #3731
        // review fixes (and their round-4, round-5, and round-6
        // continuations) change which guarded oracles exist and what they
        // confirm (terminal grammar, first-comma slice, bare-scrutinee and
        // exact-variant confirmation gates, successful exits, observed-cast
        // pins, foreign-import and callee-identity gates, binding-rooted
        // guard pins, first-transfer termination, all-arm pin collection,
        // bare-only repo scrutinees, nested-import defeats, lib-target
        // own-crate names, divergence-participating body pins, escape-free
        // if-forms, cross-package same-name defeats), so classified seams
        // derived from pre-fix oracle facts must miss.
        // 1.10 -> 1.11: the guarded facts gain the Ok-arm observation
        // decision (RIPR-SPEC-0175) and the confirmation gates require it
        // for success-payload return-value probes and seams.
        // 1.11 -> 1.12: the parser-backed shadow facts (#3727 Slice A,
        // RIPR-SPEC-0175) switch the shadow authority behind the
        // `SeamCalleeCall` relation and the guarded-match oracle on the
        // file's `used_lexical_fallback` flag. The classified cache loads
        // BEFORE any file-fact rebuild, so the 1.8 file-fact bump cannot
        // reach it — a warm pre-bump classified hit would serve pre-#3727
        // shadow classification for warm workspaces indefinitely.
        // 1.12 -> 1.13: match-arm pattern literals exclude quoted comment
        // text (#3766), so a sibling assertion observed only through a
        // pattern comment stops confirming the changed arm.
        // 1.13 -> 1.14: a predicate boundary naming a same-file integer
        // `const` resolves through the shared named-constant lookup, so a
        // warm pre-bump hit would keep an unclosable boundary gap open.
        // 1.14 -> 1.15: the Rust nesting budget moves over-deep sources to
        // lexical fallback, so classified seams derived from their old
        // parser-backed facts must miss.
        // 1.15 -> 1.16: typed semantic-body integrity (#4382).
        // 1.16 -> 1.17: BOM / non-UTF-8 Rust source decoding (#4597).
        // 1.17 -> 1.18: full classified evidence may carry a producer-owned
        // Integration new-test proposal (#4576); a warm main 1.17 hit would
        // hide Proposed targets.
        // 1.18 -> 1.19: function impl context (#4558) relates sibling-crate
        // `Type::method()` calls.
        // 1.19 -> 1.20: owner-return pins (#4478) confirm return-value
        // probes the token rule left unconfirmed.
        // 1.22 -> 1.23: integrate shared return-oracle admission after #4748.
        // 1.29 -> 1.30: related-test table body (memory/size, no evidence change).
        // 1.30 -> 1.31: unresolved seam reach reads opaque (#5411).
        // 1.31 -> 1.32: weak grip requires established activation (#5946).
        // 1.32 -> 1.33: bool-owner `assert!` pins (RIPR-SPEC-0197).
        // 1.34: combine those pins with #5713 consumed terminal guards.
        // 1.35: balanced terminal guards and actual first-failure refusal.
        // 1.33 -> 1.34: a statically contradicted exact-value assertion
        // keeps at most weak oracle credit and keeps the gap open (#6026).
        // 1.38: compose #5713 with landed #6701; refuse both predecessors.
        // 1.39 -> 1.40: probe shapes gain the parser-owned end byte (#5336).
        // 1.41: #6673 asserted-Err pins, #6695 ok_or propagation and the
        // sibling-variant reveal gate.
        // 1.41 -> 1.42: unresolved boundary inputs read infection unknown
        // (#6674, #6693, #6672, #6671).
        // 1.42 -> 1.43: one error_variant seam per error constructor (#6914).
        // 1.43 -> 1.44: returned chains and wrapping calls are twins (#6935,
        // #6938).
        // 1.44 -> 1.45: a never-true-cfg test is not a test (#6293).
        // 1.45 -> 1.46: seam owner call shape and constant value context (#5357).
        // 1.46 -> 1.47: constant-row table loops run their assertion (#5328).
        // 1.47 -> 1.48: table-row cells feed boundary pairing (#5328).
        // 1.48 -> 1.49: same-file macro_rules! test generators (#5334).
        // 1.49 -> 1.50: contradiction-activated tests lose activation credit (#7007).
        // 1.50 -> 1.51: evidence carries the producer contradiction count.
        // 1.51 -> 1.52: consumed calls emit no call_presence seam (#6677).
        // 1.52 -> 1.53: whole-value field pins (RIPR-SPEC-0225).
        // 1.53 -> 1.54: check-helper assertions admitted and paired (#6482).
        // 1.54 -> 1.55: seam IDs hash the line-ending-normalized logical
        // offset (#7203); a warm CRLF-checkout entry carries the
        // byte-spelling-shifted ID and must cold-recompute.
        // 1.55 -> 1.56: integration-target check helpers credited (#7125).
        // 1.56 -> 1.57: nested-member autotest helpers credited (#7125).
        // 1.57 -> 1.58: nested-package helpers require Cargo membership
        // so an excluded package cannot stay exposed (#7125).
        // 1.58 -> 1.59: harness=false integration helpers stay uncredited
        // (#7125).
        // 1.59 -> 1.60: test=false integration helpers stay uncredited
        // (#7125).
        // 1.60 -> 1.61: Production integration helpers without assert_eq!
        // stay uncredited (#7125).
        // 1.61 -> 1.62: returned-ledger witness and observer limitation.
        // 1.62 -> 1.63: exact fallible literal-check receipt (#4478).
        // 1.63 -> 1.64: trait-dispatch reach scoped per trait (#5577).
        // 1.64 -> 1.65: #[tokio::test] owner-return pins (#5040).
        // 1.65 -> 1.66: #[rstest] case-table owner-return pins.
        // 1.66 -> 1.67: #[rstest] fixture owner-return pins (#6578).
        // 1.67 -> 1.69: expect-test inline pins and format! tails (#6578);
        // 1.68 is allocated to #7828.
        // 1.69 -> 1.70: combine JSON and expect-test/format evidence.
        // 1.70 -> 1.71: unchanged closures in returned tails (#6578).
        // 1.71 -> 1.72: string colons mint no field probe (#6578).
        // 1.72 -> 1.73: retain match-head coverage after the colon repair.
        // 1.73 -> 1.74: accepted-Err guarded-match pins (RIPR-SPEC-0175).
        // 1.74 -> 1.75: literal variant-field patterns pin the field (#6578).
        // 1.75 -> 1.76: compose both independently allocated 1.75 semantics (#7818).
        // 1.76 -> 1.77: same-line returned comparisons gain a real sink (#8042).
        // 1.77 -> 1.78: verified expect_file golden comparisons pin (#6578).
        // 1.78 -> 1.79: early error-variant pins and payload witness (#7063).
        // 1.79 -> 1.80: compose golden-file pins, early error-variant pins
        // and returned-element field pins (RIPR-SPEC-0225 decision 9); no
        // standalone 1.79 is reusable.
        // 1.81 -> 1.82: field-selector limitation metadata (#8479).
        // 1.82 -> 1.83: canonical direct-record field match selection (#5500).
        // 1.83 -> 1.84: check-helper argument pins (RIPR-SPEC-0197).
        // 1.84 -> 1.85: call-fact budget withholding (#8600).
        // 1.85 -> 1.86: cached observed-value test file (#8948).
        // 1.86 -> 1.87: module-motion target identity and private relation evidence (#4680).
        // 1.87 -> 1.88: the `debug_assert_eq!` profile limit (#8051).
        // 1.88 -> 1.89: mock call counts observe a guard's side flip (RIPR-SPEC-0305).
        // 1.89 -> 1.90: joined `tokio::spawn` assertions pin the owner (RIPR-SPEC-0197).
        // 1.90 -> 1.91: a literal skip list lends the rows its guard lets through (RIPR-SPEC-0229).
        // 1.91 -> 1.92: caller-loop selector limit (RIPR-SPEC-0240, #5503).
        // 1.92 -> 1.93: write-only `Display::fmt` pinned by `to_string()` (RIPR-SPEC-0297, #9608).
        // 1.93 -> 1.94: fixture-receiver and recording-double limits (RIPR-SPEC-0240, #9609, #9610).
        // 1.94 -> 1.95: local macro wrapper beside a proximity oracle (RIPR-SPEC-0120, #7089).
        // 1.95 -> 1.96: pinned-shape limit (RIPR-SPEC-0240, #9440).
        // 1.96 -> 1.97: effect assertions require execution admission (#8927).
        // 1.97 -> 1.98: typed function-pointer owner pins (#9478).
        // 1.98 -> 1.99: one-line `else if` ladder tail (#9630).
        // 1.99 -> 1.100: equal-valued arms leave the first condition without a sink (#9843).
        // 1.100 -> 1.101: macro_rules! test tables index one test per row (#6925).
        // 1.101 -> 1.102: equal-valued arms of a rustfmt-layout chain (#10134).
        // 1.102 -> 1.103: cross-file macro_rules! test tables (#6925).
        // 1.103 -> 1.104: loop-accumulator update credit (#6485).
        // 1.104 -> 1.105: exported macro tables named by path (#10298).
        // 1.104 -> 1.106: table-driven loop-accumulator pin (#6485).
        // 1.106 -> 1.108: literal-row `#[test_case]` bodies (#10190); 1.107 is #10298's.
        // 1.108 -> 1.109: indirect-owner limit and `cfg_attr` test (RIPR-SPEC-0240).
        // 1.110 -> 1.111: polling-helper owner pin (RIPR-SPEC-0197, #9478).
        // 1.111 -> 1.112: arrow-separated macro table rows (#10298).
        // 1.112 -> 1.113: arrow-row oracles (RIPR-SPEC-0231 rule 9, #9619).
        // 1.113 -> 1.114: call-in-term accumulator (RIPR-SPEC-0360, #9478).
        // 1.114 -> 1.115: arrow row inputs substituted (RIPR-SPEC-0231 rule 9, #10797).
        // 1.115 -> 1.116: rebound let literal is not the argument (#10819).
        // 1.116 -> 1.117: whole suffixed decimal arguments feed repository activation (#10839).
        // 1.117 -> 1.118: scope-end carrier for a standard Drop (#10814).
        // 1.118 -> 1.119: direct boolean boundary owner grip (RIPR-SPEC-0197, #8610).
        // 1.119 -> 1.120: literal-only fold and sole-glob reach (#10479).
        // 1.120 -> 1.121: Display placeholder-edit refusal (#9836).
        // 1.121 -> 1.122: foreign embedded-type equality reading (#10684).
        // 1.122 -> 1.123: return/error matches! execution admission.
        // 1.123 -> 1.124: nested expected-macro limit (#9644) and the
        // proof-harness source role (RIPR-SPEC-0367).
        // 1.124 -> 1.125: `verus!` region limit and verification-prelude glob
        // credit (RIPR-SPEC-0369, #11703).
        // 1.125 -> 1.126: self-closed `if` statement tail (#10880).
        // 1.126 -> 1.127: those prelude globs keep assertion credit only for
        // audited locked versions (RIPR-SPEC-0369).
        // 1.127 -> 1.128: imported unit-variant receiver (#8782).
        // 1.128 -> 1.129: identical-arms predicate seam propagation (#12053).
        // 1.129 -> 1.131: an exact pin of the variant a changed error arm
        // removed is credited when its input selects that arm (#12110).
        // 1.131 -> 1.132: by-value receiver field writes are not confirmed by
        // the caller's unmoved binding (#12061).
        // 1.132 -> 1.133: proximity assertions pinning another function (#12060).
        // 1.133 -> 1.134: an assertion that pins another function through a
        // local it reads no longer confirms the arm (#12056).
        // 1.134 -> 1.135: a consumed `match` value remaps the arm result (#12143).
        // 1.135 -> 1.136: inline unwrap_err variant pin (#12266).
        // 1.136 -> 1.137: indirect-owner item scope decisions (#10162).
        // 1.137 -> 1.138: adapter-fed Err refusal (#12359).
        // 1.138 -> 1.139: table-row quoted words no longer hide the route (#12253).
        // 1.139 -> 1.140: claims payload-equality owner pin (#12304).
        // 1.140 -> 1.141: comments inside table-test callbacks no longer demote the row (#12494).
        // 1.141 -> 1.142: default-feature cfg gates register doctests (#12230).
        // 1.142 -> 1.143: adapter-fed Err is a relation (#12610).
        // 1.143 -> 1.144: file-backed snapshot with no committed `.snap` (#12189).
        // 1.144 -> 1.145: returned-value seams refuse another function's oracle (#12671).
        // 1.145 -> 1.146: shadowed bare snapshot macro (#12720).
        // 1.146 -> 1.147: multi-line claims payload-equality nomination (#12394).
        // 1.147 -> 1.148: an exact error-variant pin is no oracle on an Ok-value seam (#12722).
        // 1.148 -> 1.149: enclosing cfg gates on a doctest (#12453).
        // 1.149 -> 1.150: a pinned literal neither owner version returns does not credit (#12716).
        // 1.150 -> 1.151: renamed assertion-macro imports name the macro limit (#12779).
        // 1.151 -> 1.152: a tuple `.0` pin credits the changed `T(e)` tail (#12796).
        // 1.152 -> 1.153: bounded `.map(owner)` chains credit via the owner pin (#9478).
        // 1.153 -> 1.154: a bare `assert_matches!` around an inherent owner call reads the unplaced receiver withhold (#10666).
        // 1.154 -> 1.155: macro-generated tests borrow invocation-site name scopes only when the expansion declares nothing (#12320).
        // 1.155 -> 1.156: different-arm error pin is one fact in every view (#12733, #12734).
        // 1.156 -> 1.157: the audit credits claims payload equality via the owner pin (#12394).
        // 1.157 -> 1.158: `.map(owner)` chain credits at the first visible input (#12841).
        // 1.158 -> 1.159: boundary and oracle must be paired in the same test (#7490).
        // 1.159 -> 1.160: both independent predecessor semantics must be invalidated.
        // 1.160 -> 1.161: unread external collection-observer interception.
        // 1.158 -> 1.159: cloned callbacks cannot borrow plain-helper oracles (#13219).
        // 1.159 -> 1.160: assertion call-kind identity separates same-named owners (#12234).
        // Composed main and successor invalidate both predecessor branches.
        // 1.160 -> 1.161: unresolved field snapshots cannot remain marker-free (#13278).
        // 1.161 -> 1.162: computed local operands are not predicate boundaries (#12981).
        // 1.162 -> 1.163: a sibling-variant error pin reads weak in the record, as in the stage (#12836).
        // 1.163 -> 1.164: a placed bare `assert_matches!` names the unread-macro limit (#12829).
        // 1.164 -> 1.165: a sibling-variant guarded match reads weak in the record (#12897).
        // 1.163 -> 1.164: predicate-boundary facts carry the concrete drafted
        // boundary assertion (agent-efficiency study tweak #4).
        // 1.166 -> 1.167: a drop-in assertion import names the unverifiable-macro limit (#12886).
        // 1.167 -> 1.168: typed missing-discriminator shape (#12414).
        // 1.169 -> 1.170: positive Err-enclosing allowlist (#12474).
        // 1.170 -> 1.171: cross-file forwarding wrapper names the limit (#12886).
        // 1.171 -> 1.172: multiline Python receiver rebindings withhold protocol-entry credit (#9992).
        // 1.172 -> 1.173: `#[async_std::test]` owner-return pins (#5040).
        // 1.173 -> 1.174: local-bound proximity pin (#12264).
        // 1.174 -> 1.175: adapter-replaced error-read refusal (#12610).
        // 1.175 -> 1.176: claims field-construction pin; field value neither version computes (#12394, #12864).
        // 1.176 -> 1.177: multiline receiver rebindings rejudged (#9992).
        // 1.177 -> 1.178: per-byte slice-counter boundary credit (#5346, #12641).
        // 1.178 -> 1.180: logical-or is not closure syntax in a propagation witness (#14326).
        // 1.180 -> 1.181: success-only assertions leave the failure seam undiscriminated (#12757).
        // 1.181 -> 1.182: a same-module reader of a module-level const gains a reader entry (#13592).
        // 1.182 -> 1.183: typed boundary-input activation summary (#14951).
        // 1.183 -> 1.184: rebound std macro names refuse invocation scopes (#12852).
        // 1.185 -> 1.187: attribute-macro generated tests refuse invocation scopes (#12857).
        // 1.187 -> 1.189: std-rooted imports keep invocation scopes (#12876).
        // 1.188 / 0.190 is left for #13041.
        // 1.189 -> 1.191: env!-reading wrappers forward helper results (#10357).
        // 1.190 / 0.192 is left for #13041.
        // 1.191 -> 1.192: manifest-rebound std/core assertion roots read unknown (#10150); 1.190 is left for #13041.
        // 1.192 -> 1.193: owner calls only an untrusted inner macro holds read unknown (#16188).
        // 1.193 -> 1.194: a for over any non-empty array runs its assertion (#14116).
        // 1.194 -> 1.195: owner-result locals only an untrusted inner macro uses read unknown (#16192).
        // 1.195 -> 1.196: a propagated fallible check helper lends its assertion (#14116).
        // 1.196 -> 1.197: chained owner-result locals only an untrusted inner macro uses read unknown (#16219).
        // 1.197 -> 1.198: a discarded owner call is not a free observation beside a macro-held call (#16258).
        // 1.198 -> 1.199: include_str!/include_bytes! wrappers forward their helper result (#10357).
        // 1.199 -> 1.200: matches! or-patterns of values read weak (#16286).
        // 1.200 -> 1.201: nested-block renames settle in a test's own module file (#16277).
        // 1.201 -> 1.202: assert_eq!(matches!(..), true) follows its pattern (#16290).
        // 1.202 -> 1.204: a test-local binder of the name withholds direct credit (#14552).
        // 1.204 -> 1.205: a compared bool local follows its initializer (#16296).
        // 1.205 -> 1.206: an audited qualified logging macro is transparent (#10357).
        // 1.206 -> 1.207: constructed trait receivers and by-value twins (#15956, #15428).
        // 1.207 -> 1.208: an audited qualified value macro is transparent (#10357).
        // 1.208 -> 1.209: a standard trait method at an earlier probing step (#16040).
        // 1.209 -> 1.210: an imported serde_json json! is transparent (#10357).
        // 1.210 -> 1.211: an imported anyhow! is transparent (#10357).
        // 1.211 -> 1.212: block arms that read a parameter do not rebind it (#10357).
        // 1.212 -> 1.213: a type parameter shadows a same-spelled module helper (#12891).
        // 1.213 -> 1.214: bare imported logging macros forward (#16420).
        // 1.214 -> 1.215: item macros naming serde_json refuse json! credit (#16388).
        // 1.215 -> 1.216: source-bound failed property verification is an opaque repo limit (#10864).
        // 1.216 -> 1.217: rootless groups and bare-invocation body scoping (#16388).
        // 1.217 -> 1.218: receiver kinds read after generics (#16352);
        // the history-sync branch independently composed its import at 1.218.
        // 1.218 -> 1.219: verified calls of unrequested names stay known (#16462).
        // 1.219 -> 1.220: an unselected match arm reads activation unknown (#15359).
        // 1.219 -> 1.222: join both 1.218 meanings with swarm main (#16016).
        // 1.223 -> 1.224: expect-test fallback comparisons require their macro receiver (#7878).
        // 1.224 -> 1.225: producer-owned reach limit survives cache round trip (#5492).
        // 1.225 -> 1.226: src/bin files are macro-visibility crate roots (#10298).
        // 1.226 -> 1.228: repo field seams credit bounded whole-value pins (#7894).
        // 1.228 -> 1.229: manifest-named targets are macro-visibility crate roots (#10298).
        // 1.228 -> 1.229 (history-sync join): join the import composition with swarm main (#16016).
        // 1.229 -> 1.230 (history-sync join): the joined tree took a fresh number (#16016).
        // 1.229 -> 1.230: a path-qualified pin is read as unpinned and a peeled
        // bool payload is compared (#16400).

        // 1.231 -> 1.232: the joined tree takes a fresh number (#16016).
        assert_eq!(CACHE_SCHEMA_VERSION, "1.232");
        // 1.168 -> 1.169: plain `assert_eq!` literal withhold in the audit (#13005).
        // 0.12 -> 0.13 through 0.14 / 0.15 / 0.16 / 0.17 / 0.18: same
        // #3731 semantic transition as the outer classified-seam cache,
        // for the sharded and compact envelopes.
        // 0.18 (sharded) / 0.19 (compact): the #3727 Slice A shadow
        // authority transition — same semantic transition as the outer
        // classified-seam cache.
        // 0.19 (sharded) / 0.20 (compact): the #3766 comment-literal
        // exclusion — same semantic transition as the outer
        // classified-seam cache.
        // 0.20 (sharded) / 0.21 (compact): named-constant boundary
        // resolution — same semantic transition as the outer cache.
        // 0.21 (sharded) / 0.22 (compact): Rust nesting budget refusal —
        // same semantic transition as the outer cache.
        // 0.22 (sharded) / 0.23 (compact): typed semantic-body integrity
        // (#4382).
        // 0.23 (sharded) / 0.24 (compact): BOM / non-UTF-8 decoding (#4597).
        // 0.24 (sharded) / 0.24 (compact): #4576 Integration proposals
        // persist on full classified evidence only; compact stays empty.
        // 0.25 (sharded) / 0.25 (compact): function impl context (#4558).
        // 0.26 (sharded) / 0.26 (compact): owner-return pins (#4478) —
        // same semantic transition as the outer cache.
        // 0.28 -> 0.29: same combined semantic transition as the outer cache.
        // 0.35 -> 0.36: same related-test table body as the outer cache.
        // 0.36 -> 0.37: same unresolved-reach transition as the outer cache.
        // 0.37 -> 0.38: same weak-grip activation transition as the outer cache.
        // 0.38 -> 0.39: same bool-owner pin transition as the outer cache.
        // 0.40: same combined terminal guard transition as the outer cache.
        // 0.41: same balanced terminal guard transition as the outer cache.
        // 0.39 -> 0.40: same statically-contradicted-exact-value transition
        // as the outer cache (#6026).
        // 0.44: same combined #5713/#6701 transition as full 1.38.
        // 0.45 -> 0.46: seams gain optional span geometry (#5336).
        // 0.47: same #6673/#6695 transition as full 1.41.
        // 0.47 -> 0.48: same unresolved-boundary-input transition as 1.42.
        // 0.48 -> 0.49: same #6914 transition as full 1.43.
        // 0.50 -> 0.51: same #6293 transition as full 1.45.
        // 0.51 -> 0.52: same owner call shape transition as the outer cache.
        // 0.52 -> 0.53: same constant-row table transition as full 1.47.
        // 0.53 -> 0.54: same table-row boundary input transition as full 1.48.
        // 0.54 -> 0.55: same macro-generated test transition as the outer cache.
        // 0.55 -> 0.56: same contradiction-activation transition as full 1.50 (#7007).
        // 0.56 -> 0.57: same producer contradiction count as full 1.51.
        // 0.57 -> 0.58: same consumed-call transition as full 1.52 (#6677).
        // 0.58 -> 0.59: same RIPR-SPEC-0225 transition as full 1.53.
        // 0.59 -> 0.60: same #6482 transition as full 1.54.
        // 0.60 -> 0.61: same line-ending-normalized seam-ID transition as
        // full 1.55 (#7203).
        // 0.61 -> 0.62: same #7125 transition as full 1.56.
        // 0.62 -> 0.63: same nested-member transition as full 1.57.
        // 0.63 -> 0.64: same nested-package membership gate as full 1.58.
        // 0.64 -> 0.65: same harness=false refusal as full 1.59.
        // 0.65 -> 0.66: same test=false refusal as full 1.60.
        // 0.66 -> 0.67: same assert_eq!-only Production helper gate as
        // full 1.61.
        // 0.67 -> 0.68: same partial returned-ledger evidence as full 1.62.
        // 0.68 -> 0.69: same literal-check receipt as full 1.63.
        // 0.69 -> 0.70: same trait-dispatch scoping as the outer cache.
        // 0.70 -> 0.71: same #[tokio::test] admission as full 1.65.
        // 0.71 -> 0.72: same #[rstest] case-table admission as full 1.66.
        // 0.72 -> 0.73: same #[rstest] fixture admission as full 1.67.
        // 0.73 -> 0.75: same evidence as full 1.69 (0.74 is #7828's).
        // 0.75 -> 0.76: composed evidence as full 1.70.
        // 0.76 -> 0.77: same evidence as full 1.71.
        // 0.77 -> 0.78: same evidence as full 1.72.
        // 0.78 -> 0.79: same composed evidence as full 1.73.
        // 0.79 -> 0.80: same evidence as full 1.74.
        // 0.80 -> 0.81: same evidence as full 1.75.
        // 0.81 -> 0.82: same composed evidence as full 1.76 (#7818).
        // 0.82 -> 0.83: same returned-comparison evidence as full 1.77.
        // 0.83 -> 0.84: same golden-file pin evidence as full 1.78.
        // 0.84 -> 0.85: same early error-variant pins as full 1.79 (#7063).
        // 0.85 -> 0.86: same composed golden-file, early error-variant and
        // returned-element field pins as full 1.80.
        // 0.92 -> 0.93: same module-motion evidence as full 1.87 (#4680).
        // 0.93 -> 0.94: the cache body carries `statically_contradicted_related_tests`.
        // 0.94 -> 0.95: same `debug_` assertion limit as full 1.88 (#8051).
        // 0.95 -> 0.96: same mock call-count evidence as full 1.89.
        // 0.96 -> 0.97: same spawned-task assertion pins as full 1.90.
        // 0.97 -> 0.98: same skip-guarded table rows as full 1.91.
        // 0.98 -> 0.99: same caller-loop selector limit as full 1.92.
        // 0.99 -> 0.100: same Display string pin as full 1.93.
        // 0.100 -> 0.101: same fixture-receiver and recording-double limits as full 1.94.
        // 0.101 -> 0.102: same local-macro wrapper limit as full 1.95.
        // 0.102 -> 0.103: same pinned-shape limit as full 1.96.
        // 0.103 -> 0.104: same effect assertion admission as full 1.97 (#8927).
        // 0.104 -> 0.105: same typed function-pointer pins as full 1.98.
        // 0.105 -> 0.106: same one-line ladder tail as full 1.99.
        // 0.106 -> 0.107: same equal-arm sink limit as full 1.100.
        // 0.107 -> 0.108: same macro table tests as full 1.101 (#6925).
        // 0.108 -> 0.109: same multi-line equal-arm sink limit as full 1.102.
        // 0.109 -> 0.110: same cross-file macro tables as full 1.103 (#6925).
        // 0.110 -> 0.111: same loop-accumulator update as full 1.104 (#6485).
        // 0.111 -> 0.112: same exported macro tables as full 1.105 (#10298).
        // 0.111 -> 0.113: same table-driven loop-accumulator pin as full 1.106.
        // 0.113 -> 0.115: same `#[test_case]` transition as the outer cache.
        // 0.115 -> 0.116: same indirect-owner limit and `cfg_attr` test as full 1.109.
        // 0.117 -> 0.118: same polling-helper owner pin as full 1.111.
        // 0.118 -> 0.119: same arrow-row transition as full 1.112.
        // 0.119 -> 0.120: same arrow-row oracle as full 1.113.
        // 0.120 -> 0.121: same call-in-term accumulator as full 1.114.
        // 0.121 -> 0.122: same row-input oracle as full 1.115.
        // 0.122 -> 0.123: same rebound-let rule as full 1.116.
        // 0.123 -> 0.124: same suffixed decimal argument values as full 1.117.
        // 0.124 -> 0.125: same scope-end carrier as full 1.118.
        // 0.125 -> 0.126: same boolean boundary grip as full 1.119 (#8610).
        // 0.126 -> 0.127: same literal fold and sole-glob reach as full 1.120.
        // 0.127 -> 0.128: same Display placeholder-edit refusal as full 1.121.
        // 0.128 -> 0.129: same foreign embedded-type reading as full 1.122.
        // 0.129 -> 0.130: same matches! admission as full 1.123.
        // 0.130 -> 0.131: same nested expected-macro limit as full 1.124 (#9644).
        // 0.131 -> 0.132: same `verus!` region limit as full 1.125 (RIPR-SPEC-0369).
        // 0.132 -> 0.133: same self-closed `if` rule as full 1.126.
        // 0.133 -> 0.134: same imported-variant receiver as full 1.127 (#8782).
        // 0.134 -> 0.135: same identical-arms propagation rule as full 1.129.
        // 0.135 -> 0.136: same by-value receiver field-write rule as full 1.132.
        // 0.136 -> 0.137: same proximity rule as full 1.133 (#12060).
        // 0.137 -> 0.138: same inline unwrap_err pin as full 1.136 (#12266).
        // 0.138 -> 0.139: same indirect-owner item scope decisions as full 1.137 (#10162).
        // 0.139 -> 0.140: same adapter-fed Err refusal as full 1.138 (#12359).
        // 0.140 -> 0.141: same table-row quoted-word rule as full 1.139 (#12253).
        // 0.141 -> 0.142: same claims payload-equality pin as full 1.140 (#12304).
        // 0.142 -> 0.143: same table-callback comment rule as full 1.141 (#12494).
        // 0.143 -> 0.144: same default-feature doctest rule as full 1.142 (#12230).
        // 0.144 -> 0.145: same adapter-fed Err relation as full 1.143 (#12610).
        // 0.145 -> 0.146: same missing-snapshot rule as full 1.144 (#12189).
        // 0.146 -> 0.147: same returned-value refusal as full 1.145 (#12671).
        // 0.147 -> 0.148: same shadowed-macro rule as full 1.146 (#12720).
        // 0.148 -> 0.149: same multi-line claims nomination as full 1.147 (#12394).
        // 0.149 -> 0.150: same error-pin refusal as full 1.148 (#12722).
        // 0.150 -> 0.151: same enclosing-cfg doctest rule as full 1.149 (#12453).
        // 0.151 -> 0.152: same neither-version literal refusal as full 1.150 (#12716).
        // 0.152 -> 0.153: same renamed-assertion-import limit as full 1.151 (#12779).
        // 0.153 -> 0.154: same tuple-projection pin as full 1.152 (#12796).
        // 0.154 -> 0.155: same path-value crediting as full 1.153 (#9478).
        // 0.155 -> 0.156: same unplaced `assert_matches!` withhold as full 1.154 (#10666).
        // 0.156 -> 0.157: same generated-test invocation-scope rule as full 1.155 (#12320).
        // 0.157 -> 0.158: same different-arm error-pin rule as full 1.156 (#12733, #12734).
        // 0.158 -> 0.159: same audit claims-payload crediting as full 1.157 (#12394).
        // 0.159 -> 0.160: same all-input visibility rule as full 1.158 (#12841).
        // 0.160 -> 0.161: same boundary-oracle pairing as full 1.159 (#7490).
        // 0.161 -> 0.162: compose both independent semantic generations.
        // 0.162 -> 0.163: same external-observer refusal as full 1.161.
        // 0.160 -> 0.161: same cloned-callback withholding as full 1.159 (#13219).
        // 0.161 -> 0.162: same assertion call-kind identity as full 1.160 (#12234).
        // 0.162 -> 0.163: same field-snapshot limitation as full 1.161 (#13278).
        // 0.163 -> 0.164: same computed-local rule as full 1.162 (#12981).
        // 0.164 -> 0.165: same sibling-variant error-pin grade as full 1.163 (#12836).
        // 0.165 -> 0.166: same placed `assert_matches!` limit as full 1.164 (#12829).
        // 0.166 -> 0.167: same sibling-variant guarded-match grade as full 1.165 (#12897).
        // 0.167 -> 0.168: same drafted-boundary-assertion transition as full 1.166.
        // 0.168 -> 0.169: same drop-in import limit as full 1.167 (#12886).
        // 0.169 -> 0.170: same typed missing-discriminator shape as full 1.168 (#12414).
        // 0.171 -> 0.172: same positive Err-enclosing rule as full 1.170 (#12474).
        // 0.172 -> 0.173: same cross-file wrapper limit as full 1.171 (#12886).
        // 0.173 -> 0.174: same multiline receiver binding refusal as full 1.172 (#9992).
        // 0.174 -> 0.175: same async_std test admission as full 1.173 (#5040).
        // 0.175 -> 0.176: same local-bound proximity pin as full 1.174 (#12264).
        // 0.176 -> 0.177: same adapter-replaced refusal as full 1.175 (#12610).
        // 0.177 -> 0.178: same claims field-construction pin as full 1.176 (#12394, #12864).
        // 0.178 -> 0.179: same multiline receiver rejudgment as full 1.177 (#9992).
        // 0.179 -> 0.180: same slice-counter boundary credit as full 1.178 (#5346, #12641).
        // 0.180 -> 0.182: same logical-or field witness as full 1.180 (#14326).
        // 0.182 -> 0.183: same failure-seam success-only refusal as full 1.181 (#12757).
        // 0.183 -> 0.184: same module-const reader entry as full 1.182 (#13592).
        // 0.184 -> 0.185: same typed boundary-input summary as full 1.183 (#14951).
        // 0.185 -> 0.186: same invocation-scope refusal as full 1.184 (#12852).
        // 0.187 -> 0.189: same attribute-macro scope refusal as full 1.187 (#12857).
        // 1.186 / 0.188 is left for #13041.
        // 0.189 -> 0.191: same std-rooted import exemption as full 1.189 (#12876).
        // 0.191 -> 0.193: same env!-reading wrapper forwarding as full 1.191 (#10357).
        // 0.193 -> 0.194: same manifest-rebound assertion root as full 1.192 (#10150).
        // 0.194 -> 0.195: same macro-held owner call as full 1.193 (#16188).
        // 0.195 -> 0.196: same non-empty array loop execution as full 1.194 (#14116).
        // 0.196 -> 0.197: same macro-held owner-result local as full 1.195 (#16192).
        // 0.197 -> 0.198: same propagated fallible check helper as full 1.196 (#14116).
        // 0.198 -> 0.199: same chained owner-result local as full 1.197 (#16219).
        // 0.199 -> 0.200: same discarded owner call as full 1.198 (#16258).
        // 0.200 -> 0.201: same include-reading wrapper forwarding as full 1.199 (#10357).
        // 0.201 -> 0.202: same or-pattern oracle reading as full 1.200 (#16286).
        // 0.202 -> 0.203: same file-module nested-block rename as full 1.201 (#16277).
        // 0.203 -> 0.204: same compared-pattern oracle reading as full 1.202 (#16290).
        // 0.204 -> 0.206: same local-binder refusal as full 1.204 (#14552).
        // 0.206 -> 0.207: same compared-bool-local oracle reading as full 1.205 (#16296).
        // 0.207 -> 0.208: same audited logging-wrapper forwarding as full 1.206 (#10357).
        // 0.208 -> 0.209: same constructed trait receiver reading as full 1.207 (#15956).
        // 0.209 -> 0.210: same audited value-macro wrapper forwarding as full 1.208 (#10357).
        // 0.210 -> 0.211: same standard trait rival reading as full 1.209 (#16040).
        // 0.211 -> 0.212: same imported json! wrapper forwarding as full 1.210 (#10357).
        // 0.212 -> 0.213: same imported anyhow! wrapper forwarding as full 1.211 (#10357).
        // 0.213 -> 0.214: same block-arm parameter reading as full 1.212 (#10357).
        // 0.214 -> 0.215: same type-parameter-shadowed helper reading as full 1.213 (#12891).
        // 0.215 -> 0.216: same bare logging import route as full 1.214 (#16420).
        // 0.216 -> 0.217: same json item-macro refusal as full 1.215 (#16388).
        // 0.217 -> 0.218: same provider-failure limitation as full 1.216 (#10864).
        // 0.218 -> 0.219: same rootless-group and body-scope reading as full 1.217 (#16388).
        // 0.219 -> 0.220: same receiver kind reading after generics as full 1.218 (#16352);
        // the history-sync branch independently matched its composed import at 0.220.
        // 0.220 -> 0.221: same transparent-context scan as full 1.219 (#16462).
        // 0.221 -> 0.222: same unselected match-arm reading as full 1.220 (#15359).
        // 0.221 -> 0.224: match joined full 1.222 (#16016).
        // 0.225 -> 0.226: same expect-test fallback classification as full 1.224 (#7878).
        // 0.226 -> 0.227: same producer-owned reach limit as full 1.225 (#5492).
        // 0.227 -> 0.228: same binary-root macro visibility as full 1.226 (#10298).
        // 0.228 -> 0.230: same whole-value repo field rule as full 1.228 (#7894).
        // 0.230 -> 0.231: same manifest-named-root macro visibility as full 1.229 (#10298).
        // 0.230 -> 0.231 (history-sync join): match joined full 1.229 (#16016).
        // 0.231 -> 0.232 (history-sync join): the joined tree took a fresh number (#16016).
        // 0.231 -> 0.232: same path-qualified pin and peeled bool payload
        // reading as full 1.230 (#16400).

        // 0.233 -> 0.234: same joined-tree rule as full 1.232 (#16016).
        assert_eq!(SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION, "0.234");
        assert_eq!(COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION, "0.234");
        // 0.170 -> 0.171: same plain `assert_eq!` literal withhold as full 1.169 (#13005).
    }

    #[test]
    fn file_fact_generation_before_property_quarantine_is_a_miss() -> Result<(), String> {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        let scratch = integrity_scratch("property-quarantine-generation")?;
        let cache = RepoFileFactCache::at_dir(scratch.0.clone());
        let file = Path::new("src/property.rs");
        let source = "macro_rules! proptest { ($($t:tt)*) => {} }\nproptest! { #[test] fn phantom() { assert_eq!(gate(10), true); } }";
        let current_facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
        assert!(current_facts.tests.is_empty());
        assert_eq!(current_facts.unresolved_property_macros.len(), 1);
        let mut old_facts = current_facts.clone();
        let invented = RaRustSyntaxAdapter
            .summarize_file(file, "#[test] fn phantom() { assert_eq!(gate(10), true); }")?;
        old_facts.tests = invented.tests;
        old_facts.functions = invented.functions;
        old_facts.unresolved_property_macros.clear();
        let current_key = RepoFileFactCacheKey::new(file, source.as_bytes());
        for predecessor in ["1.15", "1.16"] {
            let old_key = RepoFileFactCacheKey {
                schema_version: predecessor.to_string(),
                ..current_key.clone()
            };
            cache.store_file_facts(&old_key, &old_facts)?;
            assert!(matches!(cache.load_file_facts(&old_key), CacheLoad::Hit(_)));
            assert!(matches!(
                cache.load_file_facts(&current_key),
                CacheLoad::Miss
            ));
        }
        cache.store_file_facts(&current_key, &current_facts)?;
        match cache.load_file_facts(&current_key) {
            CacheLoad::Hit(facts) => assert_eq!(facts, current_facts),
            other => return Err(format!("quarantined facts did not round trip: {other:?}")),
        }
        Ok(())
    }

    #[test]
    fn file_fact_store_compacts_bytes_without_changing_legacy_admission() -> Result<(), String> {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        let scratch = integrity_scratch("compact-file-facts")?;
        let cache = RepoFileFactCache::at_dir(scratch.0.clone());
        let samples = [
            ("src/empty.rs", ""),
            (
                "src/unicode.rs",
                "pub fn café() -> &'static str { \"line\\n\\\"quoted\\\"\" }\n#[test] fn check() { assert_eq!(café(), \"line\\n\\\"quoted\\\"\"); }\n",
            ),
            (
                "src/macros.rs",
                include_str!("classify/macro_item_names.rs"),
            ),
        ];
        let mut stored_bytes = 0;
        let mut legacy_bytes = 0;
        for (file, source) in samples {
            let file = Path::new(file);
            let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
            if !source.is_empty() {
                assert!(
                    !facts.functions.is_empty(),
                    "fixture must contain functions"
                );
                assert!(!facts.tests.is_empty(), "fixture must contain tests");
            }
            let key = RepoFileFactCacheKey::new(file, source.as_bytes());
            let envelope = FileFactCacheEnvelope::new(key.clone(), facts.clone());
            let legacy = serde_json::to_vec_pretty(&ChecksummedBody {
                body: &envelope,
                payload_digest: envelope.expected_digest()?,
            })
            .map_err(|err| err.to_string())?;
            cache.store_file_facts(&key, &facts)?;
            let entry = cache.entry_path(&key);
            let stored = std::fs::read(&entry).map_err(|err| err.to_string())?;
            // The stored entry frames its digest ahead of the body (#9216);
            // folded back in, it equals the legacy embedded-digest entry.
            let (digest_line, stored_body) = stored
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|sep| (&stored[..sep], &stored[sep + 1..]))
                .ok_or("stored entry must carry a digest line")?;
            assert_eq!(digest_line, envelope.expected_digest()?.as_bytes());
            let mut stored_value: serde_json::Value =
                serde_json::from_slice(stored_body).map_err(|err| err.to_string())?;
            let legacy_value: serde_json::Value =
                serde_json::from_slice(&legacy).map_err(|err| err.to_string())?;
            stored_value
                .as_object_mut()
                .ok_or("envelope must be object")?
                .insert(
                    "payload_digest".to_owned(),
                    serde_json::json!(envelope.expected_digest()?),
                );
            assert_eq!(
                stored_value, legacy_value,
                "all fields and digest stay equal"
            );
            for bytes in [&stored, &legacy] {
                std::fs::write(&entry, bytes).map_err(|err| err.to_string())?;
                match cache.load_file_facts(&key) {
                    CacheLoad::Hit(loaded) => assert_eq!(loaded, facts),
                    other => return Err(format!("old/new encoding failed admission: {other:?}")),
                }
                assert!(cache.known_file_paths().contains(file));
                let header = read_file_fact_header(&entry).ok_or("missing header")?;
                assert_eq!(header.file_path, file);
                assert_eq!(header.analyzer_version, key.analyzer_version);
            }
            // Corruption must still be rejected after reformatting. Do not
            // recompute the digest when changing a served fact.
            let mut corrupt = stored_value;
            corrupt["file_facts"]["source"] = serde_json::json!("tampered");
            std::fs::write(
                &entry,
                serde_json::to_vec(&corrupt).map_err(|err| err.to_string())?,
            )
            .map_err(|err| err.to_string())?;
            assert!(matches!(
                cache.load_file_facts(&key),
                CacheLoad::CorruptIgnored { .. }
            ));
            println!(
                "file-fact-storage {file:?}: source={} legacy={} stored={}",
                source.len(),
                legacy.len(),
                stored.len()
            );
            let mut timings = Vec::new();
            for compact in [false, true] {
                let start = std::time::Instant::now();
                for _ in 0..10 {
                    let digest = envelope.expected_digest()?;
                    let bytes = if compact {
                        encode_integrity_body_compact(&envelope, digest)?
                    } else {
                        serde_json::to_vec_pretty(&ChecksummedBody {
                            body: &envelope,
                            payload_digest: digest,
                        })
                        .map_err(|err| err.to_string())?
                    };
                    std::hint::black_box(bytes);
                }
                timings.push(start.elapsed().as_micros());
            }
            println!(
                "file-fact-encode {file:?}: rounds=10 pretty_us={} compact_us={} (debug profile; includes digest; excludes parse/IO)",
                timings[0], timings[1]
            );
            stored_bytes += stored.len();
            legacy_bytes += legacy.len();
        }
        assert!(
            stored_bytes < legacy_bytes,
            "production store must remove formatting bytes: stored={stored_bytes}, legacy={legacy_bytes}"
        );
        Ok(())
    }

    #[test]
    fn store_file_facts_writes_the_owned_envelope_bytes() -> Result<(), String> {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        // The store path borrows the key and facts instead of cloning them
        // into an owned envelope; the entry on disk must stay byte-identical
        // to what the owned envelope encodes.
        let scratch = integrity_scratch("store-owned-bytes")?;
        let cache = RepoFileFactCache::at_dir(scratch.0.clone());
        let file = Path::new("src/lib.rs");
        let source = "pub fn f(x: u32) -> u32 { if x > 0 { x + 1 } else { 0 } }\n\
                      #[test] fn t() { assert_eq!(f(1), 2); }\n";
        let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
        let key = RepoFileFactCacheKey::new(file, source.as_bytes());
        cache.store_file_facts(&key, &facts)?;
        let owned = FileFactCacheEnvelope::new(key.clone(), facts);
        let on_disk = std::fs::read(cache.entry_path(&key)).map_err(|err| err.to_string())?;
        assert_eq!(on_disk, codec::encode_file_facts(&owned)?);
        Ok(())
    }

    /// Rewrites a stored entry's JSON body. `reframe` stamps a fresh digest
    /// over the new body (a writer that produced this shape); otherwise the
    /// original digest line stays in front of the edited body (tampering).
    fn rewrite_file_fact_body(
        path: &Path,
        reframe: bool,
        edit: impl FnOnce(&mut serde_json::Value),
    ) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
        let sep = bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .filter(|_| bytes.starts_with(b"sha256:"))
            .ok_or("stored entry must be framed behind a digest line")?;
        let mut envelope: serde_json::Value =
            serde_json::from_slice(&bytes[sep + 1..]).map_err(|err| err.to_string())?;
        edit(&mut envelope);
        let body = serde_json::to_vec(&envelope).map_err(|err| err.to_string())?;
        let out = if reframe {
            framed_file_fact_entry(&body)
        } else {
            let mut out = bytes[..=sep].to_vec();
            out.extend_from_slice(&body);
            out
        };
        std::fs::write(path, out).map_err(|err| err.to_string())
    }

    #[test]
    fn file_fact_entry_with_unknown_probe_shape_kind_loads_corrupt_ignored() -> Result<(), String> {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        // #5415 step 1: unknown kind strings fail at the decode boundary.
        // This pins the full cache-load path, not just enum deserialization:
        // the entry quarantines with a decode reason and a re-stored valid
        // entry serves the same key again.
        let scratch = integrity_scratch("unknown-probe-shape-kind")?;
        let cache = RepoFileFactCache::at_dir(scratch.0.clone());
        let file = Path::new("src/lib.rs");
        let source = "fn f(x: u32) -> u32 { if x > 0 { x } else { 0 } }\n";
        let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
        if facts.probe_shapes.is_empty() {
            return Err("predicate fixture must decode at least one probe shape".to_owned());
        }
        let key = RepoFileFactCacheKey::new(file, source.as_bytes());
        cache.store_file_facts(&key, &facts)?;
        if !matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)) {
            return Err("seeded file facts must warm hit".to_owned());
        }
        let entry = cache.entry_path(&key);
        rewrite_file_fact_body(&entry, true, |envelope| {
            envelope["file_facts"]["probe_shapes"][0]["kind"] =
                serde_json::Value::String("future_shape".to_string());
        })?;
        match cache.load_file_facts(&key) {
            CacheLoad::CorruptIgnored { reason } if reason.contains("decode file facts") => {}
            other => {
                return Err(format!(
                    "unknown probe-shape kind must quarantine at decode, got {other:?}"
                ));
            }
        }
        cache.store_file_facts(&key, &facts)?;
        if !matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)) {
            return Err("re-stored valid facts must serve the quarantined key".to_owned());
        }
        Ok(())
    }

    #[test]
    fn file_fact_entry_with_legacy_bare_string_body_loads_corrupt_ignored() -> Result<(), String> {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        // #5415 step 2: a 1.20-shaped payload (bare-string bodies) placed at
        // a current entry path must quarantine at decode, never silently load.
        // This pins the full cache-load path, not just JSON-value rejection.
        let scratch = integrity_scratch("legacy-bare-string-body")?;
        let cache = RepoFileFactCache::at_dir(scratch.0.clone());
        let file = Path::new("src/lib.rs");
        let source = "fn f(x: u32) -> u32 { if x > 0 { x } else { 0 } }\n";
        let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
        if facts.functions.is_empty() {
            return Err("fixture must decode at least one function".to_owned());
        }
        let key = RepoFileFactCacheKey::new(file, source.as_bytes());
        cache.store_file_facts(&key, &facts)?;
        if !matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)) {
            return Err("seeded file facts must warm hit".to_owned());
        }
        let entry = cache.entry_path(&key);
        rewrite_file_fact_body(&entry, true, |envelope| {
            envelope["file_facts"]["functions"][0]["body"] = serde_json::Value::String(
                "fn f(x: u32) -> u32 { if x > 0 { x } else { 0 } }".to_string(),
            );
        })?;
        match cache.load_file_facts(&key) {
            CacheLoad::CorruptIgnored { reason } if reason.contains("decode file facts") => {}
            other => {
                return Err(format!(
                    "legacy bare-string body must quarantine at decode, got {other:?}"
                ));
            }
        }
        cache.store_file_facts(&key, &facts)?;
        if !matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)) {
            return Err("re-stored valid facts must serve the quarantined key".to_owned());
        }
        Ok(())
    }

    #[test]
    fn file_fact_entry_with_legacy_stored_file_calls_loads_derived() -> Result<(), String> {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        // #5415 step 3: a 1.21-shaped payload (stored file-level `calls`)
        // placed at a 1.22 entry path must still load, with the stored copy
        // ignored: derivation from per-function calls is authoritative. The
        // legacy bytes below contradict the functions on purpose, so a load
        // that trusted them would surface the phantom call.
        let scratch = integrity_scratch("legacy-stored-file-calls")?;
        let cache = RepoFileFactCache::at_dir(scratch.0.clone());
        let file = Path::new("src/lib.rs");
        let source = "fn f(x: u32) -> u32 { helper(x) }\nfn helper(y: u32) -> u32 { y }\n";
        let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
        if facts.functions.iter().all(|f| f.calls.is_empty()) {
            return Err("fixture must produce per-function calls".to_owned());
        }
        let expected = facts.file_calls();
        if expected.is_empty() {
            return Err("fixture must derive file-level calls".to_owned());
        }
        let key = RepoFileFactCacheKey::new(file, source.as_bytes());
        cache.store_file_facts(&key, &facts)?;
        if !matches!(cache.load_file_facts(&key), CacheLoad::Hit(_)) {
            return Err("seeded file facts must warm hit".to_owned());
        }
        let entry = cache.entry_path(&key);
        rewrite_file_fact_body(&entry, true, |envelope| {
            envelope["file_facts"]["calls"] = serde_json::json!([{
                "line": 999,
                "name": "phantom",
                "text": "phantom()",
            }]);
        })?;
        match cache.load_file_facts(&key) {
            CacheLoad::Hit(loaded) if loaded.file_calls() == expected => {}
            other => {
                return Err(format!(
                    "legacy stored calls must load derived from functions, got {other:?}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn empty_macro_call_predecessor_from_another_build_misses_and_current_reuses()
    -> Result<(), String> {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        let scratch = integrity_scratch("empty-macro-call-producer")?;
        let cache = RepoFileFactCache::at_dir(scratch.0.clone());
        let file = Path::new("src/lib.rs");
        let source =
            include_str!("../../../../fixtures/predicate_empty_macro_boundary/input/src/lib.rs");
        let current = RaRustSyntaxAdapter.summarize_file(file, source)?;
        assert_eq!(current.tests.len(), 1);
        let owner_call = |facts: &FileFacts| {
            facts.tests[0]
                .calls
                .iter()
                .find(|call| call.name == "discounted_total")
                .map(|call| call.text.clone())
        };
        let current_call = owner_call(&current).ok_or("missing independent real call")?;
        assert!(current_call.contains("assert_eq!(discounted_total(90, 100), 90)"));
        assert!(!current_call.contains("discounted_total(100, 100)"));
        let (old_offset, old_line) = source
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains("discard_tokens!(discounted_total"))
            .ok_or("missing mixed-line predecessor stimulus")?;
        let old_line = old_line.trim().to_string();
        // Explicit synthesized e290-shaped predecessor, not an execution of
        // an old parser. The separate retained CLI receipt owns that capture.
        let mut favorable = current.clone();
        let restore_old_text = |calls: &mut crate::analysis::facts::SharedFactSlice<
            crate::analysis::facts::CallFact,
        >| {
            for call in calls
                .make_mut()
                .iter_mut()
                .filter(|call| call.name == "discounted_total" && call.line == old_offset + 1)
            {
                call.text = old_line.clone().into();
            }
        };
        for function in &mut favorable.functions {
            restore_old_text(&mut function.calls);
        }
        for test in &mut favorable.tests {
            restore_old_text(&mut test.calls);
        }
        let current_key = RepoFileFactCacheKey::new(file, source.as_bytes());
        let old_key = RepoFileFactCacheKey {
            analyzer_version: format!(
                "{}+e29014500f09e284f88d19bcd68b99aa1496d3a5",
                env!("CARGO_PKG_VERSION")
            ),
            ..current_key.clone()
        };
        assert_eq!(old_key.schema_version, current_key.schema_version);
        assert_ne!(old_key.analyzer_version, current_key.analyzer_version);
        cache.store_file_facts(&old_key, &favorable)?;
        assert!(
            matches!(cache.load_file_facts(&old_key), CacheLoad::Hit(ref facts) if owner_call(facts) == Some(old_line.clone().into()))
        );
        assert!(matches!(
            cache.load_file_facts(&current_key),
            CacheLoad::Miss
        ));
        cache.store_file_facts(&current_key, &current)?;
        assert!(
            matches!(cache.load_file_facts(&current_key), CacheLoad::Hit(ref facts) if facts == &current)
        );
        Ok(())
    }

    #[test]
    fn discarded_property_oracle_predecessor_misses_and_current_facts_reuse() -> Result<(), String>
    {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        let scratch = integrity_scratch("discarded-property-oracle")?;
        let cache = RepoFileFactCache::at_dir(scratch.0.clone());
        let file = Path::new("src/property.rs");
        let source = "fn owner(x: i32) -> i32 { x }\n#[test]\nfn boundary() {\n let _ = owner(1);\n proptest! { ensure!(owner(1) == 1, \"discarded\"); }\n}\n";
        let current = RaRustSyntaxAdapter.summarize_file(file, source)?;
        assert_eq!(current.tests.len(), 1);
        assert!(current.tests[0].assertions.is_empty());
        let ordinary = source.replace(
            "proptest! { ensure!(owner(1) == 1, \"discarded\"); }",
            "ensure!(owner(1) == 1, \"ordinary\");",
        );
        let ordinary = RaRustSyntaxAdapter.summarize_file(file, &ordinary)?;
        assert_eq!(ordinary.tests.len(), 1);
        assert!(!ordinary.tests[0].assertions.is_empty());
        // Synthesized favorable predecessor: retain identical original source,
        // functions/tests/calls, but import a real ordinary-oracle fact into
        // the discarded span. This is not a claimed execution of the old parser.
        let mut favorable = current.clone();
        favorable.tests[0].assertions = ordinary.tests[0].assertions.clone();
        let current_key = RepoFileFactCacheKey::new(file, source.as_bytes());
        let previous_key = RepoFileFactCacheKey {
            schema_version: "1.17".to_string(),
            ..current_key.clone()
        };
        cache.store_file_facts(&previous_key, &favorable)?;
        assert!(
            matches!(cache.load_file_facts(&previous_key), CacheLoad::Hit(ref facts) if !facts.tests[0].assertions.is_empty())
        );
        assert!(matches!(
            cache.load_file_facts(&current_key),
            CacheLoad::Miss
        ));
        cache.store_file_facts(&current_key, &current)?;
        assert!(
            matches!(cache.load_file_facts(&current_key), CacheLoad::Hit(ref facts) if facts == &current && facts.tests[0].assertions.is_empty())
        );
        Ok(())
    }

    #[test]
    fn favorable_classified_predecessors_miss_and_current_values_reuse() -> Result<(), String> {
        for (semantic_predecessor, previous_full, previous_compact) in [
            ("historical", "1.27", "0.33"),
            ("historical", "1.32", "0.38"),
            ("historical", "1.33", "0.39"),
            ("historical", "1.34", "0.40"),
            ("historical", "1.35", "0.41"),
            ("historical", "1.36", "0.42"),
            ("historical", "1.37", "0.43"),
            ("historical", "1.38", "0.44"),
            ("historical", "1.71", "0.77"),
            ("historical", "1.72", "0.78"),
            ("historical", "1.73", "0.79"),
            // #7490: preserve the immediately preceding main generation.
            ("historical", "1.157", "0.159"),
            ("historical", "1.158", "0.160"),
            // Independent successors shared version numbers but not semantics.
            ("7490-boundary-pairing", "1.159", "0.161"),
            ("12010-sink-identity", "1.159", "0.161"),
            ("external-observer-interception", "1.160", "0.162"),
            ("pre-main-composition", "1.161", "0.163"),
            ("crate-alias-interception", "1.162", "0.164"),
            ("pre-field-snapshot-composition", "1.163", "0.165"),
            ("pre-returned-boundary-pairing", "1.164", "0.166"),
            ("pre-scalar-and-unit-error-identity", "1.165", "0.167"),
            ("pre-helper-and-formatted-effect-identity", "1.166", "0.168"),
            ("pre-tuple-component-identity", "1.167", "0.169"),
            ("pre-sealed-tuple-iterator-scope", "1.168", "0.170"),
            ("pre-complete-tuple-dispatch-context", "1.169", "0.171"),
            ("pre-exact-tuple-field-owner", "1.170", "0.172"),
            ("pre-main-glob-composition", "1.171", "0.173"),
            ("pre-guarded-error-limitation", "1.172", "0.174"),
            ("pre-guard-fn-token-lookup", "1.173", "0.175"),
            ("pre-borrowed-bool-pairing", "1.174", "0.176"),
            ("pre-selected-unit-error-row", "1.175", "0.177"),
            ("pre-bool-clone-dispatch", "1.176", "0.178"),
            ("pre-affirmative-observer-identity", "1.177", "0.179"),
            ("pre-composed-method-getter-identity", "1.178", "0.180"),
            ("pre-getter-default-dispatch-closure", "1.179", "0.181"),
            (
                "pre-closed-collection-and-qualified-observers",
                "1.180",
                "0.182",
            ),
            ("pre-typed-value-and-success-receipts", "1.181", "0.183"),
            (
                "pre-exact-observer-coordinates-and-scalars",
                "1.182",
                "0.184",
            ),
            ("pre-honest-transfer-and-dispatch-limits", "1.183", "0.185"),
            ("pre-per-occurrence-observer-pairing", "1.184", "0.186"),
            ("pre-typed-observer-preservation", "1.185", "0.187"),
            ("pre-observer-binding-closure", "1.186", "0.188"),
            ("pre-operator-drop-closure", "1.187", "0.189"),
            ("pre-current-swarm-and-retained-source", "1.195", "0.197"),
            ("pre-protected-rebound-and-deleted-guard", "1.196", "0.198"),
            ("pre-base-constructor-identity", "1.197", "0.199"),
            ("pre-unit-tail-statement-block", "1.201", "0.203"),
            ("pre-test-local-empty-macro", "1.200", "0.202"),
            ("pre-same-line-owner-inputs", "1.199", "0.201"),
            ("pre-selected-cargo-target", "1.198", "0.200"),
            // Protected main's last generation before this composition, and
            // the import line's own predecessor.
            ("protected-main-selected-cargo-target", "1.185", "0.187"),
            ("pre-protected-main-composition", "1.202", "0.204"),
            // Protected main's attribute-macro scope generation (#12857) and
            // the first composition it was merged into.
            ("protected-main-attribute-macro-scope", "1.187", "0.189"),
            ("protected-main-std-rooted-import", "1.189", "0.191"),
            ("pre-attribute-macro-scope-composition", "1.203", "0.205"),
            ("pre-std-rooted-import-composition", "1.204", "0.206"),
            // Both colliding 1.218/0.220 meanings must miss the joined 1.222.
            ("history-sync-composition", "1.218", "0.220"),
            ("receiver-kind-after-generics", "1.218", "0.220"),
            ("transparent-context-scan", "1.219", "0.221"),
            // Both 1.231/0.233 meanings must miss the joined 1.232.
            ("import-fresh-number", "1.231", "0.233"),
            ("bare-name-return-tail", "1.231", "0.233"),
        ] {
            for compact in [false, true] {
                for sharded in [false, true] {
                    let scratch = integrity_scratch("property-classified-generation")?;
                    let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
                    let mut current_key = empty_state().cache_key();
                    if compact {
                        current_key.schema_version =
                            COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_string();
                    }
                    let previous_key = RepoSeamCacheKey {
                        schema_version: if compact {
                            previous_compact
                        } else {
                            previous_full
                        }
                        .to_string(),
                        ..current_key.clone()
                    };
                    // Representative synthesized favorable classification, not
                    // a claimed capture from the old whole-analyzer execution.
                    let mut favorable = synthesized_discarded_oracle_classified();
                    favorable.evidence.discriminate.summary =
                        format!("Synthesized favorable {semantic_predecessor} predecessor");
                    let count = if sharded { 2 } else { 1 };
                    let store_limit = if sharded { 1 } else { 10 };
                    let favorable = vec![favorable; count];
                    cache.store_classified_seams_with_limit(
                        &previous_key,
                        &favorable,
                        None,
                        store_limit,
                    )?;
                    assert_classified_cache_values(&cache, &previous_key, &favorable)?;
                    assert!(matches!(
                        cache.load_classified_seams_with_fallback(&current_key),
                        CacheLoad::Miss
                    ));
                    if sharded {
                        assert!(cache.sharded_manifest_path(&previous_key).exists());
                        assert!(!cache.entry_path(&previous_key).exists());
                    } else {
                        let stale = std::fs::read(cache.entry_path(&previous_key))
                            .map_err(|error| error.to_string())?;
                        std::fs::write(cache.entry_path(&current_key), stale)
                            .map_err(|error| error.to_string())?;
                        assert!(matches!(
                            cache.load_classified_seams_with_fallback(&current_key),
                            CacheLoad::Miss
                        ));
                    }
                    let mut corrected = sample_classified();
                    corrected.class = SeamGripClass::ReachableUnrevealed;
                    corrected.evidence.observe.state = StageState::No;
                    corrected.evidence.discriminate.state = StageState::No;
                    let corrected = vec![corrected; count];
                    cache.store_classified_seams_with_limit(
                        &current_key,
                        &corrected,
                        None,
                        store_limit,
                    )?;
                    assert_classified_cache_values(&cache, &current_key, &corrected)?;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn favorable_shard_predecessors_are_refused_with_current_outer_key() -> Result<(), String> {
        for previous in [
            "0.33", "0.38", "0.39", "0.40", "0.41", "0.42", "0.43", "0.44", "0.159", "0.160",
            "0.161", "0.162", "0.163", "0.164", "0.165", "0.166", "0.167", "0.168", "0.169",
            "0.170",
        ] {
            for compact in [false, true] {
                let scratch = integrity_scratch("property-shard-generation")?;
                let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
                let mut key = empty_state().cache_key();
                if compact {
                    key.schema_version = COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_string();
                }
                let favorable = synthesized_discarded_oracle_classified();
                let favorable = vec![favorable; 2];
                cache.store_classified_seams_with_limit(&key, &favorable, None, 1)?;
                assert_classified_cache_values(&cache, &key, &favorable)?;
                // Hold outer identity fixed to challenge the independent shard
                // generation, rather than only missing a differently keyed path.
                let path = cache.sharded_manifest_path(&key);
                let mut manifest = codec::decode_sharded_manifest(
                    &std::fs::read(&path).map_err(|error| error.to_string())?,
                )?;
                manifest.sharded_cache_schema_version = previous.to_string();
                for shard in &manifest.shards {
                    let path = cache.sharded_entry_dir(&key).join(&shard.file);
                    let mut envelope = codec::decode_shard(
                        &std::fs::read(&path).map_err(|error| error.to_string())?,
                    )?;
                    assert_eq!(envelope.classified_seams.len(), 1);
                    assert_eq!(
                        envelope.classified_seams[0].class,
                        SeamGripClass::StronglyGripped
                    );
                    envelope.sharded_cache_schema_version = previous.to_string();
                    std::fs::write(&path, codec::encode_shard(&envelope)?)
                        .map_err(|error| error.to_string())?;
                    let seeded = codec::decode_shard(
                        &std::fs::read(path).map_err(|error| error.to_string())?,
                    )?;
                    seeded.validate_integrity()?;
                }
                std::fs::write(&path, codec::encode_sharded_manifest(&manifest)?)
                    .map_err(|error| error.to_string())?;
                let seeded = codec::decode_sharded_manifest(
                    &std::fs::read(path).map_err(|error| error.to_string())?,
                )?;
                seeded.validate_integrity()?;
                assert!(matches!(
                    cache.load_classified_seams_with_fallback(&key),
                    CacheLoad::Miss
                ));
                let corrected = vec![sample_classified(); 2];
                cache.store_classified_seams_with_limit(&key, &corrected, None, 1)?;
                assert_classified_cache_values(&cache, &key, &corrected)?;
            }
        }
        Ok(())
    }

    fn assert_classified_cache_values(
        cache: &RepoSeamFactCache,
        key: &RepoSeamCacheKey,
        expected: &[ClassifiedSeam],
    ) -> Result<(), String> {
        let CacheLoad::Hit((actual, _, _)) = cache.load_classified_seams_with_fallback(key) else {
            return Err("expected an actual nonempty classified warm hit".to_string());
        };
        assert!(!actual.is_empty());
        assert_eq!(
            serde_json::to_value(actual).map_err(|error| error.to_string())?,
            serde_json::to_value(expected).map_err(|error| error.to_string())?
        );
        Ok(())
    }

    fn synthesized_discarded_oracle_classified() -> ClassifiedSeam {
        let mut favorable = sample_classified();
        favorable.class = SeamGripClass::StronglyGripped;
        for stage in [
            &mut favorable.evidence.activate,
            &mut favorable.evidence.propagate,
            &mut favorable.evidence.observe,
            &mut favorable.evidence.discriminate,
        ] {
            stage.state = StageState::Yes;
            stage.confidence = Confidence::High;
            stage.summary = "Synthesized favorable discarded-oracle predecessor".to_string();
        }
        favorable
    }

    #[test]
    fn file_fact_generation_before_diagnostic_operands_is_a_miss() -> Result<(), String> {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        use crate::domain::OracleKind;

        let scratch = integrity_scratch("diagnostic-oracle-generation")?;
        let cache = RepoFileFactCache::at_dir(scratch.0.clone());
        let file = Path::new("src/diagnostic.rs");
        let source = r#"#[test] fn t() { assert_eq!(rdr.len(), 10, "Err(ReadError::Closed)"); }"#;
        let current_facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
        assert_eq!(current_facts.tests.len(), 1);
        assert_eq!(current_facts.tests[0].assertions.len(), 1);
        assert_eq!(
            current_facts.tests[0].assertions[0].kind,
            OracleKind::ExactValue
        );
        let current_key = RepoFileFactCacheKey::new(file, source.as_bytes());
        let previous_key = RepoFileFactCacheKey {
            schema_version: "1.14".to_string(),
            ..current_key.clone()
        };
        let mut previous_facts = current_facts.clone();
        previous_facts.tests[0].assertions[0].kind = OracleKind::ExactErrorVariant;
        cache.store_file_facts(&previous_key, &previous_facts)?;
        assert!(matches!(
            cache.load_file_facts(&previous_key),
            CacheLoad::Hit(_)
        ));
        assert!(matches!(
            cache.load_file_facts(&current_key),
            CacheLoad::Miss
        ));
        cache.store_file_facts(&current_key, &current_facts)?;
        match cache.load_file_facts(&current_key) {
            CacheLoad::Hit(facts) => assert_eq!(facts, current_facts),
            other => {
                return Err(format!(
                    "current diagnostic facts did not round trip: {other:?}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn inventory_reads_headers_and_validates_only_the_files_asked_about() -> Result<(), String> {
        let dir = isolated_dir("inventory-headers");
        ignore_remove_dir_all(&dir);
        let cache = RepoFileFactCache::at_dir(dir.clone());
        let files = ["src/a.rs", "src/b.rs", "src/c.rs"];
        for file in files {
            let key = RepoFileFactCacheKey::new(Path::new(file), file.as_bytes());
            cache.store_file_facts(&key, &FileFacts::default())?;
        }
        INTEGRITY_WORK.with(|work| work.set((0, 0, 0)));
        let known = cache.known_file_paths();
        let (snapshot_hashes, _, _) = INTEGRITY_WORK.with(std::cell::Cell::get);
        assert_eq!(snapshot_hashes, 0, "the snapshot must not hash any body");
        assert!(known.contains(Path::new("src/b.rs")));
        assert!(!known.contains(Path::new("src/missing.rs")));
        let (asked_hashes, _, _) = INTEGRITY_WORK.with(std::cell::Cell::get);
        assert_eq!(asked_hashes, 1, "only the asked file's entry is validated");
        assert_eq!(known.validated_paths().len(), files.len());
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn inventory_still_rejects_a_tampered_body_behind_a_valid_header() -> Result<(), String> {
        let dir = isolated_dir("inventory-tampered");
        ignore_remove_dir_all(&dir);
        let cache = RepoFileFactCache::at_dir(dir.clone());
        let file = Path::new("src/lib.rs");
        let key = RepoFileFactCacheKey::new(file, b"pub fn a() {}\n");
        cache.store_file_facts(&key, &FileFacts::default())?;
        let path = cache.entry_path(&key);
        rewrite_file_fact_body(&path, false, |entry| {
            entry["file_facts"]["used_lexical_fallback"] = serde_json::Value::Bool(true);
        })?;
        let known = cache.known_file_paths();
        // The snapshot keeps the tampered entry as a candidate: it judged
        // only the header. An inventory that decoded and validated every body
        // up front would already have dropped it here.
        assert!(
            known.candidates.contains_key(file),
            "the snapshot must not validate bodies"
        );
        assert!(
            !known.contains(file),
            "a header match alone must not count as a known file"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn header_prefix_matches_the_full_decode_and_falls_back_past_the_prefix() -> Result<(), String>
    {
        let dir = isolated_dir("inventory-prefix");
        ignore_remove_dir_all(&dir);
        let cache = RepoFileFactCache::at_dir(dir.clone());
        let key = RepoFileFactCacheKey::new(Path::new("src/x.rs"), b"x");
        cache.store_file_facts(&key, &FileFacts::default())?;
        let framed = std::fs::read(cache.entry_path(&key)).map_err(|err| err.to_string())?;
        // The entry is framed behind its digest line; the header sits at the
        // start of the body that follows.
        let bytes = split_framed_header(&framed).to_vec();
        assert!(
            bytes.len() < framed.len(),
            "a stored entry carries a digest header"
        );
        let full: FileFactCacheHeader =
            serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
        let from_disk =
            read_file_fact_header(&cache.entry_path(&key)).ok_or("framed header must read")?;
        assert_eq!(from_disk.file_path, full.file_path);
        // Any cut after the header fields still yields the same header.
        let cut = bytes.len().min(400);
        let prefixed = header_from_prefix(bytes.get(..cut).ok_or("short entry")?)
            .ok_or("header must parse from the entry's first bytes")?;
        assert_eq!(prefixed.file_path, full.file_path);
        assert_eq!(prefixed.analyzer_version, full.analyzer_version);
        assert_eq!(
            prefixed.file_fact_cache_schema_version,
            full.file_fact_cache_schema_version
        );
        // Header fields placed after a padding field longer than the prefix
        // are found by the whole-file fallback.
        // The bytes are spliced by hand: a `serde_json::Map` may sort its keys
        // and move the padding behind the header.
        let padded = dir.join("padded.json");
        let body = bytes
            .iter()
            .position(|byte| *byte == b'{')
            .and_then(|open| bytes.get(open + 1..))
            .ok_or("entry must be a JSON object")?;
        let mut spliced = format!(
            "{{\"padding\":\"{}\",",
            "p".repeat(2 * FILE_FACT_HEADER_PREFIX_BYTES as usize)
        )
        .into_bytes();
        spliced.extend_from_slice(body);
        std::fs::write(&padded, &spliced).map_err(|err| err.to_string())?;
        let prefix = spliced
            .get(..FILE_FACT_HEADER_PREFIX_BYTES as usize)
            .ok_or("padded entry must exceed the prefix")?;
        assert!(
            header_from_prefix(prefix).is_none(),
            "the prefix must not hold the header, so the fallback is exercised"
        );
        assert!(header_from_prefix(&[]).is_none());
        let fallback = read_file_fact_header(&padded).ok_or("fallback must find the header")?;
        assert_eq!(fallback.file_path, full.file_path);
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn file_fact_generation_before_the_guarded_grammar_fixes_is_a_miss() -> Result<(), String> {
        // #3731 review (warm caches hide guarded evidence): the guarded
        // grammar fixes change which oracle facts extraction emits
        // (bounded depth-0 terminal arms, first-comma `matches!` slices).
        // An envelope seeded under the pre-fix 1.2 generation must miss
        // the current generation's key with identical identity fields, so
        // a warm hit cannot replay conditional-failure matches and
        // message-sliced pins as live evidence.
        let dir = isolated_dir("gen-guarded-fix-facts");
        ignore_remove_dir_all(&dir);
        let cache = RepoFileFactCache::at_dir(dir.clone());
        let file = Path::new("src/guarded.rs");
        let content = "fn t() {
    match parse(input) {
        Ok(v) => {}
        Err(e) => panic!(\"{e}\")
    }
}
"
        .as_bytes()
        .to_vec();
        let previous_key = RepoFileFactCacheKey {
            schema_version: "1.2".to_string(),
            analyzer_version: crate::build_identity::cache_identity().to_string(),
            file_path: file.to_path_buf(),
            // Production derives this field via `hash_bytes`, so the seed
            // must too: the only difference from the current key is then
            // the schema generation, making the miss prove the boundary.
            content_hash: hash_bytes(&content),
        };
        cache.store_file_facts(&previous_key, &FileFacts::default())?;
        assert!(cache.entry_path(&previous_key).exists());

        // The current generation's key with identical identity must miss.
        let current_key = RepoFileFactCacheKey::new(file, &content);
        assert_ne!(previous_key.schema_version, current_key.schema_version);
        match cache.load_file_facts(&current_key) {
            CacheLoad::Miss => {}
            other => {
                return Err(format!(
                    "expected Miss across the #3731 file-fact generation transition, got {other:?}"
                ));
            }
        }
        // Seed sanity: the previous key still reads its own envelope; it
        // is only reachable by a key current code never constructs.
        match cache.load_file_facts(&previous_key) {
            CacheLoad::Hit(_) => {}
            other => {
                return Err(format!(
                    "seed sanity: previous key should read its own envelope, got {other:?}"
                ));
            }
        }
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn unavailable_cargo_identity_refuses_valid_full_and_compact_cache_payloads()
    -> Result<(), String> {
        let mut key = empty_state().cache_key();
        key.workspace_manifests_hash.push(':');
        key.workspace_manifests_hash
            .push_str(CARGO_INPUT_IDENTITY_UNAVAILABLE);
        assert!(!key.is_reusable());
        match key.require_reusable() {
            Err(reason) => assert!(reason.contains(CARGO_INPUT_IDENTITY_UNAVAILABLE)),
            Ok(()) => return Err("unavailable key passed admission".to_string()),
        }
        for label in ["full-unavailable", "compact-unavailable"] {
            let dir = isolated_dir(label);
            let cache = RepoSeamFactCache::at_dir(dir.clone());
            std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
            let envelope = CacheEnvelope::new(key.clone(), vec![sample_classified()], None);
            let bytes = codec::encode(&envelope)?;
            std::fs::write(cache.entry_path(&key), bytes).map_err(|error| error.to_string())?;
            // This is a valid checksummed same-key payload, so a miss must
            // come from admission, not missing or malformed cache bytes.
            assert!(matches!(
                cache.load_single_classified_seams(&key),
                CacheLoad::Hit(_)
            ));
            assert!(matches!(
                cache.load_classified_seams_with_fallback(&key),
                CacheLoad::Miss
            ));
            for result in [
                cache.store_classified_seams_with_limit(&key, &[sample_classified()], None, 10),
                cache.store_compact_classified_seams_with_limit(&key, &[sample_classified()], 10),
            ] {
                match result {
                    Err(reason) => assert!(reason.contains(CARGO_INPUT_IDENTITY_UNAVAILABLE)),
                    Ok(_) => {
                        return Err("unavailable key published classified evidence".to_string());
                    }
                }
            }
            std::fs::remove_dir_all(dir).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub(super) fn sample_classified() -> ClassifiedSeam {
        let seam = RepoSeam::new(
            PathBuf::from("src/foo.rs"),
            "src/foo.rs::foo",
            SeamKind::PredicateBoundary,
            42,
            10,
            "x > 5".to_string(),
            RequiredDiscriminator::BoundaryValue {
                description: "x > 5".to_string(),
            },
            ExpectedSink::ReturnValue,
        );
        let evidence = TestGripEvidence {
            seam_id: seam.id().clone(),
            related_tests: Vec::new(),
            reach: StageEvidence::new(StageState::Yes, Confidence::High, "reach"),
            unresolved_reach_limit: None,
            activate: StageEvidence::new(StageState::Unknown, Confidence::Medium, "activate"),
            propagate: StageEvidence::new(StageState::Unknown, Confidence::Medium, "propagate"),
            observe: StageEvidence::new(StageState::Weak, Confidence::Low, "observe"),
            discriminate: StageEvidence::new(StageState::No, Confidence::Low, "discriminate"),
            observed_values: Vec::new(),
            missing_discriminators: Vec::new(),
            statically_contradicted_related_tests: 0,
            new_test_target: None,
        };
        ClassifiedSeam {
            seam,
            evidence,
            class: SeamGripClass::Ungripped,
        }
    }

    fn integrity_scratch(label: &str) -> Result<IntegrityScratch, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos();
        let path = std::env::temp_dir().join(format!("ripr-integrity-{label}-{stamp}"));
        std::fs::create_dir(&path).map_err(|err| err.to_string())?;
        Ok(IntegrityScratch(path))
    }

    struct IntegrityScratch(PathBuf);
    impl Drop for IntegrityScratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn edit_integrity_payload(path: &Path, field: &str) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
        let original: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
        let mut edited = original.clone();
        let target = edited
            .get_mut(field)
            .ok_or_else(|| format!("missing {field}"))?;
        *target = match field {
            "classified_seams" => {
                let first = target
                    .get_mut("seams")
                    .and_then(serde_json::Value::as_array_mut)
                    .and_then(|seams| seams.first_mut())
                    .ok_or("must edit actual nonempty seam evidence")?;
                let summary = first
                    .get_mut("evidence")
                    .and_then(|evidence| evidence.get_mut("reach"))
                    .and_then(|reach| reach.get_mut("summary"))
                    .ok_or("missing actual reach summary")?;
                let before = summary
                    .as_str()
                    .ok_or("reach summary must be string")?
                    .to_owned();
                if before.is_empty() {
                    return Err("observed reach summary must be nonempty".to_owned());
                }
                *summary = serde_json::Value::String("!".repeat(before.len()));
                target.clone()
            }
            "seam_limit_info" => serde_json::Value::Null,
            "lexical_fallback_files" => serde_json::json!(["src/forged.rs"]),
            _ => return Err("unsupported integrity stimulus".to_owned()),
        };
        if edited == original {
            return Err("stimulus must change semantic payload".to_owned());
        }
        for (key, value) in original.as_object().ok_or("envelope must be object")? {
            if key != field && edited.get(key) != Some(value) {
                return Err("stimulus changed identity, digest, or unrelated payload".to_owned());
            }
        }
        std::fs::write(
            path,
            serde_json::to_vec(&edited).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())
    }

    #[test]
    fn full_and_sharded_envelopes_store_repeated_related_tests_once() -> Result<(), String> {
        use super::related_test_table::tests::{related, seam};
        use crate::domain::RelationReason;
        let a = related("a", RelationReason::SameModule);
        let b = related("b", RelationReason::SameModule);
        let seams = vec![
            seam(1, vec![a.clone(), b.clone()]),
            seam(2, vec![b, a.clone()]),
            seam(3, vec![a]),
        ];
        let expected = serde_json::to_value(&seams).map_err(|err| err.to_string())?;
        // Limit 10 keeps one full envelope; limit 1 shards one seam per file.
        for (label, limit) in [("full", 10), ("sharded", 1)] {
            let scratch = integrity_scratch(label)?;
            let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
            let key = empty_state().cache_key();
            cache.store_classified_seams_with_limit(&key, &seams, None, limit)?;
            let mut tables = Vec::new();
            if limit >= seams.len() {
                tables.push(cache.entry_path(&key));
            } else {
                // Follow the manifest so the check holds for any shard file layout.
                let manifest = codec::decode_sharded_manifest(
                    &std::fs::read(cache.sharded_manifest_path(&key))
                        .map_err(|err| format!("{label} manifest: {err}"))?,
                )?;
                for shard in &manifest.shards {
                    tables.push(cache.sharded_entry_dir(&key).join(&shard.file));
                }
                assert_eq!(tables.len(), seams.len());
            }
            let mut stored_tests = 0;
            for path in &tables {
                let body: serde_json::Value = serde_json::from_slice(
                    &std::fs::read(path).map_err(|err| format!("{label} {path:?}: {err}"))?,
                )
                .map_err(|err| err.to_string())?;
                stored_tests += body["classified_seams"]["related_tests"]
                    .as_array()
                    .ok_or_else(|| format!("{label}: missing related test table"))?
                    .len();
            }
            // Full: one table of 2 distinct tests; sharded: each shard holds its own.
            assert_eq!(stored_tests, if limit >= seams.len() { 2 } else { 5 });
            let CacheLoad::Hit((loaded, _, _)) = cache.load_classified_seams_with_fallback(&key)
            else {
                return Err(format!("{label}: stored seams must load"));
            };
            assert_eq!(
                serde_json::to_value(&loaded).map_err(|err| err.to_string())?,
                expected,
                "{label}"
            );
            // One shared record per distinct test, across shard files too.
            let tests = |seam: usize| &loaded[seam].evidence.related_tests;
            assert!(Arc::ptr_eq(&tests(0)[0], &tests(1)[1]), "{label}: a");
            assert!(Arc::ptr_eq(&tests(0)[0], &tests(2)[0]), "{label}: a");
            assert!(Arc::ptr_eq(&tests(0)[1], &tests(1)[0]), "{label}: b");
        }
        Ok(())
    }

    #[test]
    fn classified_reference_budget_rejects_single_and_late_shard_without_a_prefix()
    -> Result<(), String> {
        use super::related_test_table::tests::{related, seam};
        use crate::domain::RelationReason;

        let test = related("budget", RelationReason::SameModule);
        let seams = vec![
            seam(1, vec![test.clone(), test.clone()]),
            seam(2, vec![test]),
        ];
        for compact in [false, true] {
            for sharded in [false, true] {
                let scratch = integrity_scratch("reference-budget")?;
                let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
                let mut key = empty_state().cache_key();
                if compact {
                    key.schema_version = COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_owned();
                }
                cache.store_classified_seams_with_limit(
                    &key,
                    &seams,
                    None,
                    if sharded { 1 } else { 10 },
                )?;
                let load = || {
                    related_test_table::with_test_classified_reference_limit(3, || {
                        cache.load_classified_seams_with_fallback(&key)
                    })
                };
                assert!(matches!(load(), CacheLoad::Hit((ref loaded, _, _)) if loaded.len() == 2));
                related_test_table::take_test_reference_clones();
                let path = if sharded {
                    let manifest = codec::decode_sharded_manifest(
                        &std::fs::read(cache.sharded_manifest_path(&key))
                            .map_err(|err| err.to_string())?,
                    )?;
                    assert_eq!(manifest.shards.len(), 2);
                    // The manifest names a shard as `g<id>/shard-N.json`. Resolve it
                    // through the loader's own resolver so the path below is spelled
                    // the way the load-side reason spells it: on Windows a plain
                    // `join` keeps the `/` and the reason would not contain it (#13897).
                    cache.sharded_shard_path(&key, 1)?
                } else {
                    cache.entry_path(&key)
                };
                let mut body: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&path).map_err(|err| err.to_string())?)
                        .map_err(|err| err.to_string())?;
                let seam_index = if sharded { 0 } else { 1 };
                body["classified_seams"]["seams"][seam_index]["evidence"]["related_tests"] =
                    if sharded {
                        serde_json::json!([0, 0, 0, 0])
                    } else {
                        serde_json::json!([0, 0])
                    };
                std::fs::write(
                    &path,
                    serde_json::to_vec(&body).map_err(|err| err.to_string())?,
                )
                .map_err(|err| err.to_string())?;
                match load() {
                    CacheLoad::CorruptIgnored { reason } => {
                        assert!(reason.contains("related-test reference limit"), "{reason}");
                        assert!(reason.contains(&path.display().to_string()), "{reason}");
                    }
                    other => {
                        return Err(format!("over-limit generation must be rejected: {other:?}"));
                    }
                }
                assert_eq!(
                    related_test_table::take_test_reference_clones(),
                    if sharded { 2 } else { 0 },
                    "only the earlier valid shard may expand references"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn classified_reference_budget_refuses_default_scale_amplification() -> Result<(), String> {
        use super::related_test_table::tests::{related, seam};
        use crate::domain::RelationReason;

        let scratch = integrity_scratch("reference-budget-scale")?;
        let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
        let key = empty_state().cache_key();
        let seams = [seam(1, vec![related("scale", RelationReason::SameModule)])];
        cache.store_classified_seams_with_limit(&key, &seams, None, 10)?;
        let path = cache.entry_path(&key);
        let mut body: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).map_err(|err| err.to_string())?)
                .map_err(|err| err.to_string())?;
        let slot_bytes = std::mem::size_of::<Arc<RelatedTestGrip>>();
        let limit = CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES / slot_bytes.max(8);
        body["classified_seams"]["seams"][0]["evidence"]["related_tests"] =
            serde_json::Value::Array(vec![serde_json::json!(0); limit + 1]);
        let encoded = serde_json::to_vec(&body).map_err(|err| err.to_string())?;
        assert!(encoded.len() < CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES);
        related_test_table::take_test_reference_clones();
        let result = related_test_table::with_test_classified_reference_limit(limit, || {
            codec::decode(&encoded)
        });
        assert!(
            matches!(result, Err(ref reason) if reason.contains("related-test reference limit"))
        );
        assert_eq!(related_test_table::take_test_reference_clones(), 0);
        println!(
            "reference-budget: encoded={} references={} limit={} requested-slot-bytes={}",
            encoded.len(),
            limit + 1,
            limit,
            (limit + 1) * slot_bytes
        );
        Ok(())
    }

    #[test]
    fn same_key_classified_payload_and_metadata_edits_are_corrupt() -> Result<(), String> {
        for compact in [false, true] {
            let scratch = integrity_scratch(if compact { "compact" } else { "full" })?;
            let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
            let mut key = empty_state().cache_key();
            if compact {
                key.schema_version = COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_owned();
            }
            let seams = vec![sample_classified()];
            let limit = CachedSeamLimitInfo {
                analyzed: 1,
                total: 2,
                source: SeamLimitSource::Configured,
            };
            for field in [
                "classified_seams",
                "seam_limit_info",
                "lexical_fallback_files",
            ] {
                if compact {
                    cache.store_compact_classified_seams_with_limit_and_fallback(
                        &key,
                        &seams,
                        &[PathBuf::from("src/foo.rs")],
                        10,
                    )?;
                    // Compact has no capped-run input; the full owner covers that field.
                    if field == "seam_limit_info" {
                        continue;
                    }
                } else {
                    cache.store_classified_seams_with_limit_and_fallback(
                        &key,
                        &seams,
                        Some(&limit),
                        &[PathBuf::from("src/foo.rs")],
                        10,
                    )?;
                }
                if !matches!(cache.load_classified_seams_with_fallback(&key), CacheLoad::Hit((ref loaded, _, _)) if loaded.len() == 1)
                {
                    return Err("actual seeded classified entry must warm hit".to_owned());
                }
                edit_integrity_payload(&cache.entry_path(&key), field)?;
                if !matches!(
                    cache.load_classified_seams_with_fallback(&key),
                    CacheLoad::CorruptIgnored { .. }
                ) {
                    return Err(format!(
                        "{field} edit must reject matching-key entry (compact={compact})"
                    ));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn classified_integrity_rejects_whole_shard_set_and_never_hides_corrupt_single()
    -> Result<(), String> {
        let scratch = integrity_scratch("fallback")?;
        let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified(); 2];
        cache.store_classified_seams_with_limit(&key, &seams, None, 1)?;
        if cache.entry_path(&key).exists() {
            return Err("sharded seed must lack single entry".to_owned());
        }
        if !matches!(cache.load_classified_seams_with_fallback(&key), CacheLoad::Hit((ref loaded, _, _)) if loaded.len() == 2)
        {
            return Err("missing single must use complete valid shards".to_owned());
        }
        let manifest = cache.sharded_manifest_path(&key);
        let original_manifest = std::fs::read(&manifest).map_err(|err| err.to_string())?;
        edit_integrity_payload(&manifest, "lexical_fallback_files")?;
        if !matches!(
            cache.load_classified_seams_with_fallback(&key),
            CacheLoad::CorruptIgnored { .. }
        ) {
            return Err("edited manifest provenance must reject complete shard set".to_owned());
        }
        std::fs::write(&manifest, original_manifest).map_err(|err| err.to_string())?;
        let shard = cache.sharded_shard_path(&key, 0)?;
        let original = std::fs::read(&shard).map_err(|err| err.to_string())?;
        edit_integrity_payload(&shard, "classified_seams")?;
        if !matches!(
            cache.load_classified_seams_with_fallback(&key),
            CacheLoad::CorruptIgnored { .. }
        ) {
            return Err("one semantically edited shard must reject entire set".to_owned());
        }
        std::fs::write(&shard, original).map_err(|err| err.to_string())?;
        cache.store_classified_seams_with_limit(&key, &seams, None, 10)?;
        if !matches!(cache.load_sharded_classified_seams(&key), CacheLoad::Hit((ref loaded, _, _)) if loaded.len() == 2)
        {
            return Err(
                "alternative shards must still be valid before corrupt-single control".to_owned(),
            );
        }
        edit_integrity_payload(&cache.entry_path(&key), "classified_seams")?;
        if !matches!(
            cache.load_classified_seams_with_fallback(&key),
            CacheLoad::CorruptIgnored { .. }
        ) {
            return Err("corrupt single must not hide behind valid sharded fallback".to_owned());
        }
        Ok(())
    }

    #[test]
    fn digest_valid_manifest_declaring_total_beyond_shard_list_degrades_before_allocation()
    -> Result<(), String> {
        let scratch = integrity_scratch("total-seams")?;
        let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified(); 2];
        for stimulus in ["declared_total", "per_shard_count"] {
            cache.store_classified_seams_with_limit(&key, &seams, None, 1)?;
            if !matches!(
                cache.load_sharded_classified_seams(&key),
                CacheLoad::Hit((ref loaded, _, _)) if loaded.len() == 2
            ) {
                return Err("actual seeded shard set must warm hit before minting".to_owned());
            }
            // Mint an internally valid manifest: rebind the semantic digest
            // over the mutated body exactly as the codec would for a (buggy)
            // writer. Integrity is not writer authentication, so the digest
            // cannot be the control that bounds the declared total — the
            // digest-bound shard list is. Without the pre-allocation
            // cross-check, `usize::MAX` reaches `Vec::with_capacity` and
            // aborts the analysis with a capacity overflow (#4382).
            let manifest_path = cache.sharded_manifest_path(&key);
            let bytes = std::fs::read(&manifest_path).map_err(|err| err.to_string())?;
            let mut manifest = codec::decode_sharded_manifest(&bytes)?;
            match stimulus {
                "declared_total" => manifest.total_seams = usize::MAX,
                "per_shard_count" => {
                    if manifest.shards.is_empty() {
                        return Err("sharded seed must list at least one shard".to_owned());
                    }
                    manifest.shards[0].seams = usize::MAX;
                }
                other => return Err(format!("unsupported stimulus {other}")),
            }
            std::fs::write(&manifest_path, codec::encode_sharded_manifest(&manifest)?)
                .map_err(|err| err.to_string())?;
            if !matches!(
                cache.load_sharded_classified_seams(&key),
                CacheLoad::CorruptIgnored { .. }
            ) {
                return Err(format!(
                    "{stimulus} beyond the shard list must degrade to a named rebuild, not abort"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn integrity_policy_checks_current_digest_after_decoded_identity_and_excludes_invalid_inventory()
    -> Result<(), String> {
        let scratch = integrity_scratch("policy")?;
        let file_cache = RepoFileFactCache::at_dir(scratch.0.join("file"));
        let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"pub fn value() {}\n");
        let facts = FileFacts {
            path: PathBuf::from("src/lib.rs"),
            source: "pub fn value() {}\n".into(),
            ..FileFacts::default()
        };
        file_cache
            .store_file_facts(&key, &facts)
            .map_err(|err| err.to_string())?;
        let entry = file_cache.entry_path(&key);
        let original = std::fs::read(&entry).map_err(|err| err.to_string())?;
        for digest in [None, Some(serde_json::json!("sha256:invalid"))] {
            let mut value: serde_json::Value =
                serde_json::from_slice(split_framed_header(&original))
                    .map_err(|err| err.to_string())?;
            let object = value.as_object_mut().ok_or("envelope must be object")?;
            object.remove("payload_digest");
            if let Some(digest) = digest {
                object.insert("payload_digest".to_owned(), digest);
            }
            std::fs::write(
                &entry,
                serde_json::to_vec(&value).map_err(|err| err.to_string())?,
            )
            .map_err(|err| err.to_string())?;
            if !matches!(
                file_cache.load_file_facts(&key),
                CacheLoad::CorruptIgnored { .. }
            ) || !file_cache.known_file_paths().validated_paths().is_empty()
            {
                return Err("current invalid digest must reject evidence and inventory".to_owned());
            }
            let object = value.as_object_mut().ok_or("envelope must be object")?;
            object.insert(
                "file_fact_cache_schema_version".to_owned(),
                serde_json::json!("1.9"),
            );
            std::fs::write(
                &entry,
                serde_json::to_vec(&value).map_err(|err| err.to_string())?,
            )
            .map_err(|err| err.to_string())?;
            if !matches!(file_cache.load_file_facts(&key), CacheLoad::Miss)
                || !file_cache.known_file_paths().validated_paths().is_empty()
            {
                return Err(
                    "old decoded generation must invalidate before missing/bad digest".to_owned(),
                );
            }
        }
        file_cache
            .store_file_facts(&key, &facts)
            .map_err(|err| err.to_string())?;
        if !file_cache
            .known_file_paths()
            .contains(Path::new("src/lib.rs"))
        {
            return Err("valid entry must remain inventory".to_owned());
        }
        let mut signed: FileFactCacheEnvelope =
            codec::decode_file_facts(&std::fs::read(&entry).map_err(|err| err.to_string())?)?
                .envelope;
        signed.file_facts.source = "changed semantic source".into();
        std::fs::write(&entry, codec::encode_file_facts(&signed)?)
            .map_err(|err| err.to_string())?;
        if !matches!(file_cache.load_file_facts(&key), CacheLoad::Hit(ref loaded) if loaded.source.as_ref() == "changed semantic source")
        {
            return Err(
                "recomputed valid checksum is integrity, not writer authentication".to_owned(),
            );
        }
        Ok(())
    }

    fn write_invalid_integrity(path: &Path, digest: Option<&str>) -> Result<(), String> {
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).map_err(|err| err.to_string())?)
                .map_err(|err| err.to_string())?;
        let object = value.as_object_mut().ok_or("envelope must be object")?;
        object.remove("payload_digest");
        if let Some(digest) = digest {
            object.insert("payload_digest".to_owned(), serde_json::json!(digest));
        }
        std::fs::write(
            path,
            serde_json::to_vec(&value).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())
    }

    #[test]
    fn integrity_missing_and_bad_digest_reject_all_classified_and_fingerprint_families()
    -> Result<(), String> {
        for compact in [false, true] {
            for sharded in [false, true] {
                let scratch = integrity_scratch("digest-families")?;
                let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
                let mut key = empty_state().cache_key();
                if compact {
                    key.schema_version = COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_owned();
                }
                let seams = vec![sample_classified(); 2];
                for digest in [None, Some("sha256:bad")] {
                    let store_limit = if sharded { 1 } else { 10 };
                    cache.store_classified_seams_with_limit_and_fallback(
                        &key,
                        &seams,
                        None,
                        &[PathBuf::from("src/fallback.rs")],
                        store_limit,
                    )?;
                    let manifest_or_single = if sharded {
                        cache.sharded_manifest_path(&key)
                    } else {
                        cache.entry_path(&key)
                    };
                    write_invalid_integrity(&manifest_or_single, digest)?;
                    if !matches!(
                        cache.load_classified_seams_with_fallback(&key),
                        CacheLoad::CorruptIgnored { .. }
                    ) {
                        return Err(format!(
                            "invalid digest served classified family compact={compact} sharded={sharded}"
                        ));
                    }
                    // #4475 shipped unsigned nesting-budget generations. Even
                    // when copied into the new entry path, their decoded
                    // generation must miss before digest admission.
                    let invalid_bytes =
                        std::fs::read(&manifest_or_single).map_err(|err| err.to_string())?;
                    let previous_outer = if compact { "0.22" } else { "1.15" };
                    let previous_generations = if sharded {
                        vec![
                            ("schema_version", previous_outer),
                            ("sharded_cache_schema_version", "0.21"),
                            // #8479: even copied old field-selector entries must miss.
                            ("schema_version", if compact { "0.87" } else { "1.81" }),
                            ("sharded_cache_schema_version", "0.87"),
                            ("schema_version", if compact { "0.88" } else { "1.82" }),
                            ("sharded_cache_schema_version", "0.88"),
                            ("schema_version", if compact { "0.89" } else { "1.83" }),
                            ("sharded_cache_schema_version", "0.89"),
                        ]
                    } else {
                        vec![
                            ("schema_version", previous_outer),
                            ("schema_version", if compact { "0.87" } else { "1.81" }),
                            ("schema_version", if compact { "0.88" } else { "1.82" }),
                            ("schema_version", if compact { "0.89" } else { "1.83" }),
                        ]
                    };
                    for (field, previous) in previous_generations {
                        let mut value: serde_json::Value = serde_json::from_slice(&invalid_bytes)
                            .map_err(|err| err.to_string())?;
                        value
                            .as_object_mut()
                            .ok_or("envelope must be object")?
                            .insert(field.to_owned(), serde_json::json!(previous));
                        std::fs::write(
                            &manifest_or_single,
                            serde_json::to_vec(&value).map_err(|err| err.to_string())?,
                        )
                        .map_err(|err| err.to_string())?;
                        if !matches!(
                            cache.load_classified_seams_with_fallback(&key),
                            CacheLoad::Miss
                        ) {
                            return Err(format!(
                                "previous classified generation must miss: compact={compact} sharded={sharded} field={field}"
                            ));
                        }
                    }
                    if sharded {
                        cache.store_classified_seams_with_limit(&key, &seams, None, 1)?;
                        write_invalid_integrity(&cache.sharded_shard_path(&key, 1)?, digest)?;
                        if !matches!(
                            cache.load_classified_seams_with_fallback(&key),
                            CacheLoad::CorruptIgnored { .. }
                        ) {
                            return Err("invalid later shard must reject whole set".to_owned());
                        }
                    }
                }
            }
        }
        let scratch = integrity_scratch("fingerprint-digest")?;
        let cache = RepoCorpusFingerprintCache::at_dir(scratch.0.clone());
        for digest in [None, Some("sha256:bad")] {
            cache.store(Path::new("/repo"), "fingerprint", "real-content")?;
            let path = cache.entry_path("fingerprint");
            write_invalid_integrity(&path, digest)?;
            if !matches!(
                cache.lookup_detailed(Path::new("/repo"), "fingerprint"),
                CorpusFingerprintLookup::Corrupt(_)
            ) {
                return Err("current fingerprint invalid digest must corrupt".to_owned());
            }
            if !matches!(
                cache.lookup_detailed(Path::new("/foreign"), "fingerprint"),
                CorpusFingerprintLookup::Incompatible(_)
            ) {
                return Err("decoded fingerprint identity invalidates before digest".to_owned());
            }
        }
        Ok(())
    }

    #[test]
    fn integrity_nonempty_cold_warm_work_counts_and_timings_are_bounded() -> Result<(), String> {
        let scratch = integrity_scratch("work")?;
        let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified(); 32];
        let rounds = 20;
        INTEGRITY_WORK.with(|work| work.set((0, 0, 0)));
        let start = std::time::Instant::now();
        for _ in 0..rounds {
            cache.store_classified_seams_with_limit(&key, &seams, None, 100)?;
        }
        let cold_elapsed = start.elapsed();
        let cold = INTEGRITY_WORK.with(std::cell::Cell::get);
        if cold != (rounds, rounds, rounds) {
            return Err(format!("unexpected actual cold work {cold:?}"));
        }
        INTEGRITY_WORK.with(|work| work.set((0, 0, 0)));
        let start = std::time::Instant::now();
        for _ in 0..rounds {
            match cache.load_classified_seams_with_fallback(&key) {
                CacheLoad::Hit((loaded, None, fallback))
                    if loaded.len() == seams.len() && fallback.is_empty() =>
                {
                    if serde_json::to_vec(&loaded).map_err(|err| err.to_string())?
                        != serde_json::to_vec(&seams).map_err(|err| err.to_string())?
                    {
                        return Err("warm workload differs from seeded evidence".to_owned());
                    }
                }
                other => return Err(format!("nonempty warm workload must hit: {other:?}")),
            }
        }
        let warm_elapsed = start.elapsed();
        let warm = INTEGRITY_WORK.with(std::cell::Cell::get);
        if warm != (rounds, rounds, 0) {
            return Err(format!("unexpected actual warm work {warm:?}"));
        }
        eprintln!(
            "integrity workload: seams={} rounds={rounds} cold(hash,body,envelope)={cold:?} cold_us={} warm(hash,body,envelope)={warm:?} warm_us={} (includes IO; not a speed guarantee)",
            seams.len(),
            cold_elapsed.as_micros(),
            warm_elapsed.as_micros()
        );
        Ok(())
    }

    #[test]
    fn integrity_large_full_and_compact_envelopes_preserve_complete_warm_evidence()
    -> Result<(), String> {
        for (compact, count) in [
            (false, CLASSIFIED_SEAM_CACHE_STORE_LIMIT),
            (true, COMPACT_CLASSIFIED_SEAM_CACHE_STORE_LIMIT),
        ] {
            let scratch = integrity_scratch(if compact {
                "large-compact"
            } else {
                "large-full"
            })?;
            let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
            let mut key = empty_state().cache_key();
            if compact {
                key.schema_version = COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION.to_owned();
            }
            let mut seams = vec![sample_classified(); count];
            for (index, seam) in seams.iter_mut().enumerate() {
                seam.evidence.reach.summary = format!("large envelope evidence {index}");
            }
            let fallback = vec![PathBuf::from("src/foo.rs")];
            cache.store_classified_seams_with_limit_and_fallback(
                &key, &seams, None, &fallback, count,
            )?;
            match cache.load_classified_seams_with_fallback(&key) {
                CacheLoad::Hit((loaded, None, actual_fallback))
                    if loaded.len() == count && actual_fallback == fallback =>
                {
                    // Compare every record while keeping the comparison buffer to one record.
                    for (actual, expected) in loaded.iter().zip(&seams) {
                        if serde_json::to_vec(actual).map_err(|err| err.to_string())?
                            != serde_json::to_vec(expected).map_err(|err| err.to_string())?
                        {
                            return Err(
                                "large warm envelope lost or changed semantic evidence".to_owned()
                            );
                        }
                    }
                    eprintln!(
                        "large integrity envelope: compact={compact} seams={} complete warm hit (no numeric peak-memory claim)",
                        loaded.len()
                    );
                }
                CacheLoad::Hit((loaded, limit, actual_fallback)) => {
                    return Err(format!(
                        "large warm envelope mismatch: compact={compact} expected_count={count} actual_count={} limit={limit:?} expected_fallback_count={} actual_fallback_count={}",
                        loaded.len(),
                        fallback.len(),
                        actual_fallback.len()
                    ));
                }
                CacheLoad::Miss => return Err("large warm envelope unexpectedly missed".to_owned()),
                CacheLoad::CorruptIgnored { reason } => {
                    let bounded_reason: String = reason.chars().take(512).collect();
                    return Err(format!("large warm envelope was corrupt: {bounded_reason}"));
                }
            }
        }
        Ok(())
    }

    /// One minor generation before `current` (`"1.225"` -> `"1.224"`): a
    /// schema string an older producer wrote, never equal to `current`.
    fn earlier_cache_generation(current: &str) -> Result<String, String> {
        let (major, minor) = current
            .split_once('.')
            .ok_or_else(|| format!("cache generation `{current}` has no minor part"))?;
        let minor: u32 = minor
            .parse()
            .map_err(|err| format!("cache generation `{current}` minor: {err}"))?;
        let earlier = minor
            .checked_sub(1)
            .ok_or_else(|| format!("cache generation `{current}` has no earlier minor"))?;
        Ok(format!("{major}.{earlier}"))
    }

    #[test]
    fn typed_reach_limit_survives_cold_then_warm_and_previous_generation_is_a_miss()
    -> Result<(), String> {
        // #5492: the producer-owned `unresolved_reach_limit` is replayed on a
        // warm hit (full and compact envelopes), and an entry an older
        // producer wrote without it, under the generation before the field,
        // is never reused by the current generation's key. The earlier
        // generation is derived from the current one so a later bump cannot
        // leave this literal stale.
        for (compact, current) in [
            (false, CACHE_SCHEMA_VERSION),
            (true, COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION),
        ] {
            let previous = earlier_cache_generation(current)?;
            let scratch = integrity_scratch(if compact {
                "typed-reach-compact"
            } else {
                "typed-reach-full"
            })?;
            let cache = RepoSeamFactCache::at_dir(scratch.0.clone());
            let mut key = empty_state().cache_key();
            key.schema_version = current.to_owned();
            let mut limited = sample_classified();
            limited.evidence.reach = StageEvidence::new(
                StageState::Opaque,
                Confidence::Low,
                "Reach unresolved (rust_trait_dispatch_unresolved): `fmt` is a trait method",
            );
            limited.evidence.unresolved_reach_limit =
                Some(crate::domain::StaticLimitKind::RustTraitDispatchUnresolved);
            let plain = sample_classified();
            let seams = vec![limited.clone(), plain];

            // Cold run stores; the warm run loads the same identity.
            cache.store_classified_seams_with_limit(
                &key,
                &seams,
                None,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )?;
            let warm = match cache.load_classified_seams_with_fallback(&key) {
                CacheLoad::Hit((loaded, None, _)) => loaded,
                other => {
                    return Err(format!(
                        "compact={compact}: expected warm Hit, got {other:?}"
                    ));
                }
            };
            let limits: Vec<_> = warm
                .iter()
                .map(|seam| seam.evidence.unresolved_reach_limit)
                .collect();
            if limits
                != [
                    Some(crate::domain::StaticLimitKind::RustTraitDispatchUnresolved),
                    None,
                ]
            {
                return Err(format!(
                    "compact={compact}: warm limits differ from cold: {limits:?}"
                ));
            }
            if !warm[0]
                .evidence
                .names_static_limit(crate::domain::StaticLimitKind::RustTraitDispatchUnresolved)
            {
                return Err(format!(
                    "compact={compact}: warm evidence lost the typed reach limit"
                ));
            }

            // An older producer's entry: same identity, no typed limit.
            let mut previous_key = key.clone();
            previous_key.schema_version = previous.to_owned();
            let mut stale = limited;
            stale.evidence.unresolved_reach_limit = None;
            cache.store_classified_seams_with_limit(
                &previous_key,
                &[stale],
                None,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )?;
            match cache.load_classified_seams_with_fallback(&previous_key) {
                CacheLoad::Hit((loaded, _, _))
                    if loaded[0].evidence.unresolved_reach_limit.is_none() => {}
                other => {
                    return Err(format!(
                        "compact={compact}: seed sanity, previous key should read its own entry, got {other:?}"
                    ));
                }
            }
            let fresh_dir = integrity_scratch(if compact {
                "typed-reach-compact-fresh"
            } else {
                "typed-reach-full-fresh"
            })?;
            let fresh = RepoSeamFactCache::at_dir(fresh_dir.0.clone());
            fresh.store_classified_seams_with_limit(
                &previous_key,
                &[sample_classified()],
                None,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )?;
            match fresh.load_classified_seams_with_fallback(&key) {
                CacheLoad::Miss => {}
                other => {
                    return Err(format!(
                        "compact={compact}: previous-generation entry was reused: {other:?}"
                    ));
                }
            }
        }
        Ok(())
    }

    pub(super) fn empty_state() -> WorkspaceState<'static> {
        WorkspaceState {
            workspace_root: Path::new("/repo"),
            files: &[],
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
    }

    pub(super) fn isolated_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("ripr-cache-{label}-{}", uuid_like()))
    }

    /// A git work tree whose `cache/` directory a repository could ship (#7780).
    fn work_tree_with_cache_dir(label: &str) -> Result<(PathBuf, PathBuf), String> {
        let root = isolated_dir(label);
        ignore_remove_dir_all(&root);
        let cache_dir = root.join("target").join("ripr").join("cache");
        std::fs::create_dir_all(&cache_dir).map_err(|err| format!("mkdir cache: {err}"))?;
        crate::git::run_git(&root, &["init", "-q"]).map_err(|err| format!("git init: {err}"))?;
        Ok((root, cache_dir))
    }

    fn track_cache_dir(root: &Path, cache_dir: &Path) -> Result<(), String> {
        // `-f`: the default `.gitignore` of most projects ignores `target/`, but
        // a repository author is free to force-add a planted tree.
        let relative = cache_dir
            .strip_prefix(root)
            .map_err(|err| format!("cache dir outside root: {err}"))?
            .to_string_lossy()
            .into_owned();
        crate::git::run_git(root, &["add", "-f", "--", &relative])
            .map_err(|err| format!("git add: {err}"))?;
        Ok(())
    }

    #[test]
    fn given_cache_entries_tracked_by_git_when_classified_load_runs_then_none_is_admitted()
    -> Result<(), String> {
        // #7780: the payload digest is an unkeyed corruption check, so bytes
        // the repository ships are indistinguishable from bytes ripr wrote.
        // Tracked cache files must be refused, not served as analysis.
        let (root, cache_dir) = work_tree_with_cache_dir("tracked-classified")?;
        let key = empty_state().cache_key();
        let seams = vec![sample_classified()];
        RepoSeamFactCache::at_dir(cache_dir.clone())
            .store_classified_seams_with_limit(
                &key,
                &seams,
                None,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )
            .map_err(|err| format!("store should succeed: {err}"))?;
        // Control: the same bytes in an untracked cache of the same work tree
        // are served, so the refusal below is caused by tracking alone.
        let untracked = RepoSeamFactCache::at_dir(cache_dir.clone());
        if !matches!(untracked.load_classified_seams(&key), CacheLoad::Hit(_)) {
            return Err("untracked control entry must be a hit".to_owned());
        }
        track_cache_dir(&root, &cache_dir)?;
        let tracked = RepoSeamFactCache::at_dir(cache_dir.clone());
        let outcome = tracked.load_classified_seams_with_fallback(&key);
        ignore_remove_dir_all(&root);
        match outcome {
            CacheLoad::CorruptIgnored { reason } if reason.contains("tracked by Git") => Ok(()),
            other => Err(format!("tracked cache must be refused, got {other:?}")),
        }
    }

    #[test]
    fn given_file_fact_entry_tracked_by_git_when_load_runs_then_it_is_not_admitted()
    -> Result<(), String> {
        use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
        let (root, cache_dir) = work_tree_with_cache_dir("tracked-file-facts")?;
        let file = Path::new("src/lib.rs");
        let source = "fn f(x: u32) -> u32 { if x > 0 { x } else { 0 } }\n";
        let facts = RaRustSyntaxAdapter.summarize_file(file, source)?;
        let key = RepoFileFactCacheKey::new(file, source.as_bytes());
        RepoFileFactCache::at_dir(cache_dir.clone()).store_file_facts(&key, &facts)?;
        if !matches!(
            RepoFileFactCache::at_dir(cache_dir.clone()).load_file_facts(&key),
            CacheLoad::Hit(_)
        ) {
            return Err("untracked control entry must be a hit".to_owned());
        }
        track_cache_dir(&root, &cache_dir)?;
        let outcome = RepoFileFactCache::at_dir(cache_dir.clone()).load_file_facts(&key);
        ignore_remove_dir_all(&root);
        match outcome {
            CacheLoad::CorruptIgnored { reason } if reason.contains("tracked by Git") => Ok(()),
            other => Err(format!("tracked entry must be refused, got {other:?}")),
        }
    }

    /// #12432: the tracked-base advisory names the exact bound untrack
    /// command, so the operator can cure the trap instead of only reading
    /// about it. The command binds `-C` to the containing work-tree root and
    /// passes the repo-relative base pathspec — safe here because every
    /// indexed path under the base sits in a registered cache layer.
    #[test]
    fn given_tracked_cache_base_when_reason_runs_then_it_names_the_bound_untrack_command()
    -> Result<(), String> {
        let (root, cache_dir) = work_tree_with_cache_dir("tracked-base-cure")?;
        // Git does not index empty directories: plant the committed entry the
        // trap is about before force-adding the base, under a registered
        // cache layer so the base-wide command owns everything it names.
        let layer_dir = cache_dir.join("repo-file-facts").join("v1");
        std::fs::create_dir_all(&layer_dir).map_err(|err| format!("mkdir layer: {err}"))?;
        std::fs::write(layer_dir.join("committed-entry.json"), "{}")
            .map_err(|err| format!("plant entry: {err}"))?;
        track_cache_dir(&root, &cache_dir)?;
        let reason =
            cache_base_untrusted_reason(&cache_dir).ok_or("tracked base must produce a reason")?;
        ignore_remove_dir_all(&root);
        let expected_pathspec = crate::analysis::artifact_root_pathspec(
            cache_dir
                .strip_prefix(&root)
                .map_err(|err| format!("cache dir outside root: {err}"))?,
        );
        for needle in [
            "tracked by Git",
            "exact untrack command: git -C ",
            &format!("--literal-pathspecs rm --cached -r -- {expected_pathspec}"),
        ] {
            assert!(
                reason.contains(needle),
                "reason missing {needle:?}: {reason}"
            );
        }
        Ok(())
    }

    /// PR #12582 review control: a relocated cache base that shares its
    /// directory with the project's own tracked files keeps the refusal but
    /// names NO command — a base-wide `git rm --cached -r` would untrack
    /// files ripr neither created nor owns, and a wrong actionable repair
    /// signal is worse than a missed advisory.
    #[test]
    fn given_shared_base_with_non_cache_tracked_files_when_reason_runs_then_no_command_is_named()
    -> Result<(), String> {
        let (root, cache_dir) = work_tree_with_cache_dir("shared-base-cure")?;
        // The reviewer's fixture shape: a tracked cache entry AND a tracked
        // non-cache file under the same relocated base.
        let layer_dir = cache_dir.join("repo-file-facts").join("v1");
        std::fs::create_dir_all(&layer_dir).map_err(|err| format!("mkdir layer: {err}"))?;
        std::fs::write(layer_dir.join("entry.json"), "{}")
            .map_err(|err| format!("plant entry: {err}"))?;
        std::fs::write(cache_dir.join("manifest.json"), "{}")
            .map_err(|err| format!("plant non-cache file: {err}"))?;
        track_cache_dir(&root, &cache_dir)?;
        let reason =
            cache_base_untrusted_reason(&cache_dir).ok_or("tracked base must produce a reason")?;
        ignore_remove_dir_all(&root);
        assert!(reason.contains("tracked by Git"), "{reason}");
        assert!(
            !reason.contains("exact untrack command"),
            "shared base must not name a base-wide command: {reason}"
        );
        Ok(())
    }

    /// #12432 control: an untracked base keeps its silent warm path — no
    /// reason, no command. A tracked base outside any Git work tree cannot
    /// happen (the tracked answer requires a work tree), so the clause-less
    /// degradation is covered by construction.
    #[test]
    fn given_untracked_cache_base_when_reason_runs_then_no_reason_and_no_command()
    -> Result<(), String> {
        let (root, cache_dir) = work_tree_with_cache_dir("untracked-base-cure")?;
        let reason = cache_base_untrusted_reason(&cache_dir);
        ignore_remove_dir_all(&root);
        assert_eq!(reason, None, "untracked base must stay a silent miss");
        Ok(())
    }

    /// #12432: the emission guard dedupes the run-stable base-class reasons
    /// per process — one report per base, a second base still reports — and
    /// never touches ordinary per-entry corruption reasons, which keep the
    /// per-build count+first-reason line.
    #[test]
    fn given_base_class_reasons_when_emission_claims_run_then_one_per_base_and_ordinary_never_dedupes()
    -> Result<(), String> {
        let label = std::process::id();
        let tracked_a = format!("cache dir /probe/{label}/a {TRACKED_CACHE_BASE_MARKER}, rest");
        let tracked_b = format!("cache dir /probe/{label}/b {TRACKED_CACHE_BASE_MARKER}, rest");
        // First claim per base wins; the byte-identical repeat of the same
        // base (what every later build would carry) is suppressed.
        assert!(claim_base_untrusted_reason_emission(&tracked_a));
        assert!(!claim_base_untrusted_reason_emission(&tracked_a));
        // The second-base control proves a key, not a global mute.
        assert!(claim_base_untrusted_reason_emission(&tracked_b));
        assert!(!claim_base_untrusted_reason_emission(&tracked_b));
        // Ordinary corruption reasons never dedupe here.
        for _ in 0..2 {
            assert!(claim_base_untrusted_reason_emission("read failed"));
        }
        // The not-a-directory classification stays outside the guard.
        let not_a_dir = format!("cache dir is not a directory: /probe/{label}");
        for _ in 0..2 {
            assert!(claim_base_untrusted_reason_emission(&not_a_dir));
        }
        // The unconfirmable class dedupes like the tracked class.
        let unconfirmable =
            format!("cache dir /probe/{label}/c {UNCONFIRMABLE_CACHE_BASE_MARKER} it: err");
        assert!(claim_base_untrusted_reason_emission(&unconfirmable));
        assert!(!claim_base_untrusted_reason_emission(&unconfirmable));
        Ok(())
    }

    /// The producer's wordings and the classifier share the markers, so a
    /// produced reason always classifies as base-class and a drifted wording
    /// fails here instead of silently deduping (or not) at the emission sites.
    #[test]
    fn given_produced_base_reasons_when_classified_then_both_classes_match() -> Result<(), String> {
        let (root, cache_dir) = work_tree_with_cache_dir("classify-tracked")?;
        std::fs::write(cache_dir.join("committed-entry.json"), "{}")
            .map_err(|err| format!("plant entry: {err}"))?;
        track_cache_dir(&root, &cache_dir)?;
        let tracked =
            cache_base_untrusted_reason(&cache_dir).ok_or("tracked base must produce a reason")?;
        ignore_remove_dir_all(&root);
        assert!(is_base_untrusted_reason(&tracked), "{tracked}");
        let unconfirmable = format!(
            "cache dir /x {UNCONFIRMABLE_CACHE_BASE_MARKER} it holds no tracked files: boom"
        );
        assert!(is_base_untrusted_reason(&unconfirmable), "{unconfirmable}");
        for ordinary in [
            "read failed",
            "cache dir is not a directory: /x",
            "sharded manifest expected 1 shards but listed 2",
        ] {
            assert!(
                !is_base_untrusted_reason(ordinary),
                "ordinary reason must not dedupe: {ordinary}"
            );
        }
        Ok(())
    }

    fn scoped_sample_inventory() -> PersistedScopedInventory {
        PersistedScopedInventory {
            classified: Vec::new(),
            classified_seams_considered: 0,
            total_rust_files: 1,
            total_production_files: 1,
            scoped_production_files: Vec::new(),
            changed_production_files: Vec::new(),
            parser_declined_files: Vec::new(),
            immediate_caller_files: Vec::new(),
            unevaluated_seams: 0,
            repo_seam_limit: PersistedSeamLimit::NotComputed,
        }
    }

    #[test]
    fn given_scoped_inventory_entries_tracked_by_git_when_load_or_store_runs_then_both_refuse()
    -> Result<(), String> {
        let (root, cache_dir) = work_tree_with_cache_dir("tracked-scoped")?;
        let key = empty_state().cache_key();
        let untracked = RepoScopedInventoryCache::at_dir(cache_dir.clone());
        untracked.store(&key, b"id", scoped_sample_inventory())?;
        // Control: untracked, the same entry is served.
        if !matches!(untracked.load(&key, b"id"), CacheLoad::Hit(_)) {
            return Err("untracked control entry must be a hit".to_owned());
        }
        track_cache_dir(&root, &cache_dir)?;
        let tracked = RepoScopedInventoryCache::at_dir(cache_dir.clone());
        let loaded = tracked.load(&key, b"id");
        let stored = tracked.store(&key, b"id", scoped_sample_inventory());
        ignore_remove_dir_all(&root);
        match loaded {
            CacheLoad::CorruptIgnored { reason } if reason.contains("tracked by Git") => {}
            other => return Err(format!("tracked entry must be refused, got {other:?}")),
        }
        match stored {
            Err(reason) if reason.contains("tracked by Git") => Ok(()),
            other => Err(format!(
                "store into a tracked root must fail, got {other:?}"
            )),
        }
    }

    #[test]
    fn given_cache_base_is_a_regular_file_when_scoped_inventory_runs_then_both_refuse()
    -> Result<(), String> {
        let dir = isolated_dir("scoped-base-is-file");
        ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("fixture setup failed: {err}"))?;
        let base = dir.join("cache-is-a-file");
        std::fs::write(&base, "not a directory\n")
            .map_err(|err| format!("fixture setup failed: {err}"))?;
        let cache = RepoScopedInventoryCache::at_dir(base.clone());
        let key = empty_state().cache_key();
        let expected = format!("cache dir is not a directory: {}", base.display());
        let loaded = cache.load(&key, b"id");
        let stored = cache.store(&key, b"id", scoped_sample_inventory());
        ignore_remove_dir_all(&dir);
        match loaded {
            CacheLoad::CorruptIgnored { reason } if reason == expected => {}
            other => return Err(format!("expected the base-is-file reason, got {other:?}")),
        }
        match stored {
            Err(reason) if reason == expected => Ok(()),
            other => Err(format!(
                "store must fail with the same reason, got {other:?}"
            )),
        }
    }

    #[test]
    fn production_constructors_probe_the_cache_base_they_resolve() {
        // The tracked-cache gate probes `base`; every production constructor
        // must hand it the same root `RIPR_CACHE_DIR` / the default resolves,
        // or the gate would inspect a directory the entries do not live in.
        let root = isolated_dir("constructor-base");
        let expected = cache_base_dir(&root);
        assert_eq!(RepoFileFactCache::at(&root).base, expected);
        assert_eq!(RepoSeamFactCache::at(&root).base, expected);
        assert_eq!(
            RepoSeamFactCache::at_compact_classified(&root).base,
            expected
        );
    }

    #[test]
    fn given_cache_outside_any_work_tree_when_load_runs_then_entries_are_still_served()
    -> Result<(), String> {
        // Not every cache sits in a repository (`RIPR_CACHE_DIR`, extracted
        // trees); a plain directory must keep its warm path.
        let dir = isolated_dir("outside-work-tree");
        ignore_remove_dir_all(&dir);
        let key = empty_state().cache_key();
        RepoSeamFactCache::at_dir(dir.clone())
            .store_classified_seams_with_limit(
                &key,
                &[sample_classified()],
                None,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )
            .map_err(|err| format!("store should succeed: {err}"))?;
        let outcome = RepoSeamFactCache::at_dir(dir.clone()).load_classified_seams(&key);
        ignore_remove_dir_all(&dir);
        match outcome {
            CacheLoad::Hit(_) => Ok(()),
            other => Err(format!("plain directory must stay warm, got {other:?}")),
        }
    }

    #[test]
    fn given_no_cache_when_load_runs_then_miss_is_returned() -> Result<(), String> {
        let dir = isolated_dir("cold");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir);
        let key = empty_state().cache_key();
        match cache.load_classified_seams(&key) {
            CacheLoad::Miss => Ok(()),
            other => Err(format!("expected Miss on missing cache dir, got {other:?}")),
        }
    }

    #[test]
    fn given_unchanged_inputs_when_cache_is_warm_then_classified_seams_are_reused()
    -> Result<(), String> {
        let dir = isolated_dir("warm");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified()];
        cache
            .store_classified_seams_with_limit(
                &key,
                &seams,
                None,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )
            .map_err(|err| format!("store should succeed: {err}"))?;
        let result = match cache.load_classified_seams(&key) {
            CacheLoad::Hit((loaded, limit_info)) => {
                if loaded.len() != seams.len() {
                    Err(format!(
                        "warm path should return stored seams, got {} vs {}",
                        loaded.len(),
                        seams.len()
                    ))
                } else if loaded[0].seam.id().as_str() != seams[0].seam.id().as_str() {
                    Err(format!(
                        "round-trip should preserve seam id, got {} vs {}",
                        loaded[0].seam.id().as_str(),
                        seams[0].seam.id().as_str()
                    ))
                } else if loaded[0].class != seams[0].class {
                    Err(format!(
                        "round-trip should preserve class, got {:?} vs {:?}",
                        loaded[0].class, seams[0].class
                    ))
                } else if limit_info.is_some() {
                    Err(format!(
                        "complete run should store None limit_info, got {limit_info:?}"
                    ))
                } else {
                    Ok(())
                }
            }
            other => Err(format!("expected Hit on warm cache, got {other:?}")),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    #[test]
    fn given_fallback_cache_entry_when_warm_load_runs_then_provenance_is_replayed()
    -> Result<(), String> {
        let dir = isolated_dir("fallback-provenance");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let fallback_files = vec![PathBuf::from("src/z.rs"), PathBuf::from("src/a.rs")];
        cache
            .store_classified_seams_with_limit_and_fallback(
                &key,
                &[sample_classified()],
                None,
                &fallback_files,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )
            .map_err(|err| format!("store fallback provenance: {err}"))?;

        let result = match cache.load_classified_seams_with_fallback(&key) {
            CacheLoad::Hit((_, None, loaded_files)) => {
                if loaded_files != fallback_files {
                    Err(format!(
                        "warm cache must replay fallback files, got {loaded_files:?}"
                    ))
                } else {
                    Ok(())
                }
            }
            other => Err(format!(
                "expected fallback provenance cache hit, got {other:?}"
            )),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    #[test]
    fn given_large_classified_entry_when_cache_store_runs_then_shards_are_written()
    -> Result<(), String> {
        let dir = isolated_dir("large-shard");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified(); 2];
        let status = cache
            .store_classified_seams_with_limit(&key, &seams, None, 1)
            .map_err(|err| format!("large classified seam cache should shard: {err}"))?;

        assert_eq!(status.label, "sharded_ok_seams_2_shards_2_limit_1");
        assert!(
            !cache.entry_path(&key).exists(),
            "sharded cache store should not write a monolithic classified seam entry"
        );
        assert!(
            cache.sharded_manifest_path(&key).exists(),
            "sharded cache store should write a manifest"
        );
        assert!(
            cache
                .sharded_shard_path(&key, 0)
                .ok()
                .is_some_and(|path| path.exists()),
            "sharded cache store should write the first shard"
        );
        assert!(
            cache
                .sharded_shard_path(&key, 1)
                .ok()
                .is_some_and(|path| path.exists()),
            "sharded cache store should write the second shard"
        );

        match cache.load_classified_seams(&key) {
            CacheLoad::Hit((loaded, _)) if loaded.len() == 2 => {}
            other => return Err(format!("expected sharded cache hit, got {other:?}")),
        }

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn classified_cache_store_limit_rejects_zero_direct_limit() -> Result<(), String> {
        let dir = isolated_dir("zero-limit");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let err =
            match cache.store_classified_seams_with_limit(&key, &[sample_classified()], None, 0) {
                Ok(status) => {
                    return Err(format!(
                        "zero direct cache limit should fail, got {}",
                        status.label
                    ));
                }
                Err(err) => err,
            };

        assert!(
            err.contains("positive"),
            "zero direct cache limit should produce positive-limit diagnostic: {err}"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn classified_cache_store_limit_defaults_to_20k_when_env_missing() -> Result<(), String> {
        let limit =
            classified_seam_cache_store_limit_from_env(Err(std::env::VarError::NotPresent))?;

        assert_eq!(limit, CLASSIFIED_SEAM_CACHE_STORE_LIMIT);
        Ok(())
    }

    #[test]
    fn classified_cache_store_limit_accepts_positive_env_override() -> Result<(), String> {
        let limit = classified_seam_cache_store_limit_from_env(Ok("25000".to_string()))?;

        assert_eq!(limit, 25_000);
        Ok(())
    }

    #[test]
    fn classified_cache_store_limit_rejects_invalid_env_override() -> Result<(), String> {
        for value in ["", "0", "not-a-number"] {
            let err = match classified_seam_cache_store_limit_from_env(Ok(value.to_string())) {
                Ok(limit) => {
                    return Err(format!(
                        "invalid classified cache env value {value:?} should fail, got limit {limit}"
                    ));
                }
                Err(err) => err,
            };
            assert!(
                err.contains(CLASSIFIED_SEAM_CACHE_STORE_LIMIT_ENV),
                "diagnostic should name env var for {value:?}: {err}"
            );
            assert!(
                err.contains("positive integer"),
                "diagnostic should describe expected value for {value:?}: {err}"
            );
        }
        Ok(())
    }

    #[test]
    fn classified_cache_store_limit_can_be_raised_for_large_entries() -> Result<(), String> {
        let dir = isolated_dir("classified-raised-limit");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified(); 2];

        cache
            .store_classified_seams_with_limit(&key, &seams, None, 2)
            .map_err(|err| format!("raised classified cache limit should allow store: {err}"))?;

        match cache.load_classified_seams(&key) {
            CacheLoad::Hit((loaded, _)) if loaded.len() == 2 => {}
            other => {
                return Err(format!(
                    "expected classified cache hit after raised limit: {other:?}"
                ));
            }
        }

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn compact_cache_store_limit_defaults_to_100k_when_env_missing() -> Result<(), String> {
        let limit = compact_classified_seam_cache_store_limit_from_env(Err(
            std::env::VarError::NotPresent,
        ))?;

        assert_eq!(limit, COMPACT_CLASSIFIED_SEAM_CACHE_STORE_LIMIT);
        Ok(())
    }

    #[test]
    fn compact_cache_store_limit_accepts_positive_env_override() -> Result<(), String> {
        let limit = compact_classified_seam_cache_store_limit_from_env(Ok("200000".to_string()))?;

        assert_eq!(limit, 200_000);
        Ok(())
    }

    #[test]
    fn compact_cache_store_limit_rejects_invalid_env_override() -> Result<(), String> {
        for value in ["", "0", "not-a-number"] {
            let err = match compact_classified_seam_cache_store_limit_from_env(
                Ok(value.to_string()),
            ) {
                Ok(limit) => {
                    return Err(format!(
                        "invalid compact cache env value {value:?} should fail, got limit {limit}"
                    ));
                }
                Err(err) => err,
            };
            assert!(
                err.contains(COMPACT_CLASSIFIED_SEAM_CACHE_STORE_LIMIT_ENV),
                "diagnostic should name env var for {value:?}: {err}"
            );
            assert!(
                err.contains("positive integer"),
                "diagnostic should describe expected value for {value:?}: {err}"
            );
        }
        Ok(())
    }

    #[test]
    fn compact_cache_store_limit_controls_shard_size() -> Result<(), String> {
        let dir = isolated_dir("compact-large-shard");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified(); 2];

        let status = cache
            .store_compact_classified_seams_with_limit(&key, &seams, 1)
            .map_err(|err| format!("configured compact cache limit should shard: {err}"))?;

        assert_eq!(status.label, "sharded_ok_seams_2_shards_2_limit_1");
        assert!(
            !cache.entry_path(&key).exists(),
            "sharded compact cache store should not write a monolithic entry"
        );
        match cache.load_classified_seams(&key) {
            CacheLoad::Hit((loaded, _)) if loaded.len() == 2 => {}
            other => return Err(format!("expected compact sharded cache hit: {other:?}")),
        }

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn given_missing_sharded_cache_file_when_loading_then_corrupt_ignored_is_reported()
    -> Result<(), String> {
        let dir = isolated_dir("missing-shard");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified(); 2];

        cache
            .store_classified_seams_with_limit(&key, &seams, None, 1)
            .map_err(|err| format!("large classified seam cache should shard: {err}"))?;
        std::fs::remove_file(cache.sharded_shard_path(&key, 1)?)
            .map_err(|err| format!("remove shard fixture: {err}"))?;

        match cache.load_classified_seams(&key) {
            CacheLoad::CorruptIgnored { reason } => {
                assert!(
                    reason.contains("missing sharded cache file"),
                    "missing shard should be named in corrupt reason: {reason}"
                );
            }
            other => {
                return Err(format!(
                    "expected CorruptIgnored for missing sharded cache file, got {other:?}"
                ));
            }
        }

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn compact_cache_store_limit_can_be_raised_for_large_entries() -> Result<(), String> {
        let dir = isolated_dir("compact-raised-limit");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified(); 2];

        cache
            .store_compact_classified_seams_with_limit(&key, &seams, 2)
            .map_err(|err| format!("raised compact cache limit should allow store: {err}"))?;

        match cache.load_classified_seams(&key) {
            CacheLoad::Hit((loaded, _)) if loaded.len() == 2 => {}
            other => {
                return Err(format!(
                    "expected compact cache hit after raised limit: {other:?}"
                ));
            }
        }

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn given_changed_file_content_hash_when_cache_is_loaded_then_old_entry_is_treated_as_miss()
    -> Result<(), String> {
        let dir = isolated_dir("changed");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let path = PathBuf::from("src/foo.rs");
        let original_files = [(path.clone(), b"fn foo() {}\n".to_vec())];
        let original_key = WorkspaceState {
            workspace_root: Path::new("/repo"),
            files: &original_files,
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key();
        cache
            .store_classified_seams_with_limit(
                &original_key,
                &[sample_classified()],
                None,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )
            .map_err(|err| format!("store original: {err}"))?;
        let new_files = [(path, b"fn foo() { let x = 1; }\n".to_vec())];
        let new_key = WorkspaceState {
            workspace_root: Path::new("/repo"),
            files: &new_files,
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key();
        if original_key.files_content_hash == new_key.files_content_hash {
            return Err("different file content must produce different files_content_hash".into());
        }
        let result = match cache.load_classified_seams(&new_key) {
            CacheLoad::Miss => Ok(()),
            other => Err(format!(
                "expected Miss after file content change, got {other:?}"
            )),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    #[test]
    fn python_project_marker_presence_changes_cache_identity() -> Result<(), String> {
        let root = isolated_dir("python-project-marker-inputs");
        ignore_remove_dir_all(&root);
        std::fs::create_dir_all(&root).map_err(|err| format!("create workspace: {err}"))?;
        let cache_key = || {
            WorkspaceState {
                workspace_root: &root,
                files: &[],
                cfg_features: None,
                config_text: None,
                test_intent_text: None,
                suppressions_text: None,
            }
            .cache_key()
        };
        let baseline = cache_key();

        for marker in PYTHON_PROJECT_MARKERS {
            let marker_path = root.join(marker);
            std::fs::write(&marker_path, "first")
                .map_err(|err| format!("write {marker}: {err}"))?;
            let present = cache_key();
            assert_ne!(
                baseline.workspace_manifests_hash, present.workspace_manifests_hash,
                "creating {marker} must invalidate the cache identity"
            );
            assert_ne!(baseline.filename(), present.filename());

            std::fs::write(&marker_path, "second")
                .map_err(|err| format!("rewrite {marker}: {err}"))?;
            let edited = cache_key();
            assert_eq!(
                present.workspace_manifests_hash, edited.workspace_manifests_hash,
                "Python detection consumes {marker} presence, not contents"
            );

            std::fs::remove_file(&marker_path).map_err(|err| format!("remove {marker}: {err}"))?;
            let removed = cache_key();
            assert_eq!(
                baseline.workspace_manifests_hash, removed.workspace_manifests_hash,
                "removing {marker} must restore the baseline identity"
            );
        }

        ignore_remove_dir_all(&root);
        Ok(())
    }

    #[cfg(feature = "lang-typescript")]
    #[test]
    fn typescript_detection_inputs_change_cache_identity() -> Result<(), String> {
        let root = isolated_dir("typescript-detection-inputs");
        ignore_remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
        let cache_key = || {
            WorkspaceState {
                workspace_root: &root,
                files: &[],
                cfg_features: None,
                config_text: None,
                test_intent_text: None,
                suppressions_text: None,
            }
            .cache_key()
        };
        let baseline = cache_key();

        let marker = root.join("tsconfig.json");
        std::fs::write(&marker, "{}").map_err(|err| format!("write marker: {err}"))?;
        let with_marker = cache_key();
        assert_ne!(
            baseline.workspace_manifests_hash,
            with_marker.workspace_manifests_hash
        );
        std::fs::write(&marker, "{\"a\":1}").map_err(|err| format!("rewrite marker: {err}"))?;
        assert_eq!(
            with_marker.workspace_manifests_hash,
            cache_key().workspace_manifests_hash,
            "content-only edits preserve the presence identity"
        );
        std::fs::remove_file(&marker).map_err(|err| format!("remove marker: {err}"))?;
        assert_eq!(
            baseline.workspace_manifests_hash,
            cache_key().workspace_manifests_hash
        );

        std::fs::write(root.join("src/api.generated.ts"), "x")
            .map_err(|err| format!("write generated: {err}"))?;
        assert_eq!(
            baseline.workspace_manifests_hash,
            cache_key().workspace_manifests_hash,
            "generated TypeScript does not participate"
        );
        let source = root.join("src/app.ts");
        std::fs::write(&source, "x").map_err(|err| format!("write source: {err}"))?;
        assert_ne!(
            baseline.workspace_manifests_hash,
            cache_key().workspace_manifests_hash
        );
        std::fs::remove_file(&source).map_err(|err| format!("remove source: {err}"))?;
        std::fs::remove_file(root.join("src/api.generated.ts"))
            .map_err(|err| format!("remove generated: {err}"))?;
        assert_eq!(
            baseline.workspace_manifests_hash,
            cache_key().workspace_manifests_hash
        );

        ignore_remove_dir_all(&root);
        Ok(())
    }

    #[cfg(feature = "lang-typescript")]
    #[test]
    fn package_led_javascript_root_changes_cache_identity() -> Result<(), String> {
        let root = isolated_dir("javascript-led-root");
        ignore_remove_dir_all(&root);
        std::fs::create_dir_all(&root).map_err(|err| format!("create workspace: {err}"))?;
        let identity = || hash_workspace_manifests(&root);
        let cargo_only = hash_named_workspace_files(&root, "Cargo.toml");

        // JavaScript with no manifest is not detected: the identity stays the
        // bare Cargo identity (the early-return path), byte for byte.
        std::fs::write(root.join("index.js"), "x").map_err(|err| format!("write index: {err}"))?;
        assert!(!detect_javascript_led_root(&root));
        assert_eq!(identity(), cargo_only);

        let manifest = root.join("package.json");
        std::fs::write(&manifest, "{}").map_err(|err| format!("write package.json: {err}"))?;
        assert!(detect_javascript_led_root(&root));
        let with_manifest = identity();
        assert_ne!(with_manifest, cargo_only, "package.json creation flips it");

        std::fs::write(&manifest, "{\"name\":\"edited\"}")
            .map_err(|err| format!("rewrite package.json: {err}"))?;
        assert_eq!(
            with_manifest,
            identity(),
            "content-only package.json edits preserve the presence identity"
        );

        std::fs::remove_file(&manifest).map_err(|err| format!("remove package.json: {err}"))?;
        assert_eq!(identity(), cargo_only, "package.json deletion restores it");

        // A manifest alone is not a marker either.
        std::fs::remove_file(root.join("index.js")).map_err(|err| format!("remove: {err}"))?;
        std::fs::write(&manifest, "{}").map_err(|err| format!("write package.json: {err}"))?;
        assert_eq!(identity(), cargo_only);

        // #11419: each package-led source directory (`src/`, `test/`,
        // `tests/`) participates in the identity, mirroring the detector's
        // own per-directory coverage — not just the root source.
        for dir in ["src", "test", "tests"] {
            let source = root.join(dir).join("present.js");
            std::fs::create_dir_all(root.join(dir))
                .map_err(|err| format!("create {dir}: {err}"))?;
            std::fs::write(&source, "x").map_err(|err| format!("write {dir}: {err}"))?;
            assert!(
                detect_javascript_led_root(&root),
                "{dir}/ source selects the adapter"
            );
            assert_ne!(
                identity(),
                cargo_only,
                "creating the first {dir} source must invalidate the cache identity"
            );

            std::fs::remove_file(&source).map_err(|err| format!("remove {dir}: {err}"))?;
            assert_eq!(
                identity(),
                cargo_only,
                "removing the last {dir} source must restore the baseline identity"
            );

            // Nested sources are covered by the recursive detector walk.
            let nested = root.join(dir).join("pkg").join("nested.js");
            std::fs::create_dir_all(root.join(dir).join("pkg"))
                .map_err(|err| format!("create {dir}/pkg: {err}"))?;
            std::fs::write(&nested, "x").map_err(|err| format!("write {dir}/pkg: {err}"))?;
            assert_ne!(
                identity(),
                cargo_only,
                "nested {dir} sources participate in detection identity"
            );
            std::fs::remove_file(&nested).map_err(|err| format!("remove nested {dir}: {err}"))?;
        }

        ignore_remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn flat_python_presence_changes_detection_cache_identity() -> Result<(), String> {
        let root = isolated_dir("flat-python-presence");
        std::fs::create_dir_all(&root).map_err(|err| format!("mkdir: {err}"))?;
        let baseline = hash_workspace_manifests(&root);
        let source = root.join("shop.py");
        std::fs::write(&source, "first").map_err(|err| format!("write: {err}"))?;
        let present = hash_workspace_manifests(&root);
        assert_ne!(baseline, present);
        std::fs::write(&source, "second").map_err(|err| format!("edit: {err}"))?;
        assert_eq!(present, hash_workspace_manifests(&root));
        std::fs::write(root.join("test_shop.py"), "test").map_err(|err| format!("test: {err}"))?;
        std::fs::remove_file(&source).map_err(|err| format!("remove source: {err}"))?;
        assert_eq!(present, hash_workspace_manifests(&root));
        std::fs::remove_file(root.join("test_shop.py"))
            .map_err(|err| format!("remove test: {err}"))?;
        std::fs::write(root.join("generated_shop.py"), "ignored")
            .map_err(|err| format!("generated: {err}"))?;
        assert_eq!(baseline, hash_workspace_manifests(&root));
        ignore_remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn python_source_dir_presence_changes_cache_identity() -> Result<(), String> {
        let root = isolated_dir("python-source-dir-inputs");
        ignore_remove_dir_all(&root);
        std::fs::create_dir_all(&root).map_err(|err| format!("create workspace: {err}"))?;
        let cache_key = || {
            WorkspaceState {
                workspace_root: &root,
                files: &[],
                cfg_features: None,
                config_text: None,
                test_intent_text: None,
                suppressions_text: None,
            }
            .cache_key()
        };
        let baseline = cache_key();

        for dir in PYTHON_SOURCE_DIR_MARKERS {
            std::fs::create_dir_all(root.join(dir))
                .map_err(|err| format!("create {dir}: {err}"))?;
            let source_file = root.join(dir).join("pricing.py");
            std::fs::write(&source_file, "first").map_err(|err| format!("write {dir}: {err}"))?;
            let present = cache_key();
            assert_ne!(
                baseline.workspace_manifests_hash, present.workspace_manifests_hash,
                "creating the first {dir} source must invalidate the cache identity"
            );
            assert_ne!(baseline.filename(), present.filename());

            std::fs::write(&source_file, "second")
                .map_err(|err| format!("rewrite {dir}: {err}"))?;
            let edited = cache_key();
            assert_eq!(
                present.workspace_manifests_hash, edited.workspace_manifests_hash,
                "Python detection consumes {dir} source presence, not contents"
            );

            std::fs::remove_file(&source_file).map_err(|err| format!("remove {dir}: {err}"))?;
            let removed = cache_key();
            assert_eq!(
                baseline.workspace_manifests_hash, removed.workspace_manifests_hash,
                "removing the last {dir} source must restore the baseline identity"
            );

            // Nested sources are covered by recursive detection.
            std::fs::create_dir_all(root.join(dir).join("pkg"))
                .map_err(|err| format!("create {dir}/pkg: {err}"))?;
            let nested_file = root.join(dir).join("pkg").join("mod.py");
            std::fs::write(&nested_file, "x").map_err(|err| format!("write {dir}/pkg: {err}"))?;
            let nested = cache_key();
            assert_ne!(
                baseline.workspace_manifests_hash, nested.workspace_manifests_hash,
                "nested {dir} sources participate in detection identity"
            );
            std::fs::remove_file(&nested_file).map_err(|err| format!("remove {dir}/pkg: {err}"))?;
        }

        // Generated and excluded-directory files are not detection inputs,
        // so they must not invalidate the identity either.
        std::fs::create_dir_all(root.join("src").join(".venv"))
            .map_err(|err| format!("create src/.venv: {err}"))?;
        std::fs::write(root.join("src").join("client_pb2.py"), "x")
            .map_err(|err| format!("write generated: {err}"))?;
        std::fs::write(root.join("src").join(".venv").join("lib.py"), "x")
            .map_err(|err| format!("write excluded: {err}"))?;
        let irrelevant = cache_key();
        assert_eq!(
            baseline.workspace_manifests_hash, irrelevant.workspace_manifests_hash,
            "generated and excluded-directory sources never change detection"
        );

        ignore_remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn workspace_manifest_and_lockfile_changes_change_cache_identity() -> Result<(), String> {
        let root = isolated_dir("workspace-inputs");
        ignore_remove_dir_all(&root);
        std::fs::create_dir_all(&root).map_err(|err| format!("create workspace: {err}"))?;
        std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\n")
            .map_err(|err| format!("write manifest: {err}"))?;
        std::fs::write(root.join("Cargo.lock"), "version = 4\n")
            .map_err(|err| format!("write lockfile: {err}"))?;
        let files: [(PathBuf, Vec<u8>); 0] = [];
        let baseline = WorkspaceState {
            workspace_root: &root,
            files: &files,
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key();

        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crate\"]\n",
        )
        .map_err(|err| format!("change manifest: {err}"))?;
        std::fs::write(root.join("Cargo.lock"), "version = 4\n# changed\n")
            .map_err(|err| format!("change lockfile: {err}"))?;
        let updated = WorkspaceState {
            workspace_root: &root,
            files: &files,
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key();

        assert_ne!(
            baseline.workspace_manifests_hash,
            updated.workspace_manifests_hash
        );
        assert_ne!(baseline.lockfile_hash, updated.lockfile_hash);
        assert_ne!(baseline.filename(), updated.filename());
        ignore_remove_dir_all(&root);
        Ok(())
    }

    /// #15040: a workspace member outside the root is read by classification
    /// but is not in the corpus, so the production key must move when that
    /// member's trait names or manifest move. An edit there that declares no
    /// trait is the control: it keeps the key, so the entry is still reused.
    #[test]
    fn out_of_root_member_changes_change_cache_identity() -> Result<(), String> {
        let base = isolated_dir("out-of-root-member");
        ignore_remove_dir_all(&base);
        let root = base.join("ws");
        let shared = base.join("shared");
        std::fs::create_dir_all(&root).map_err(|err| format!("create workspace: {err}"))?;
        std::fs::create_dir_all(shared.join("src"))
            .map_err(|err| format!("create member: {err}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"../shared\"]\n",
        )
        .map_err(|err| format!("write manifest: {err}"))?;
        std::fs::write(shared.join("Cargo.toml"), "[package]\nname = \"shared\"\n")
            .map_err(|err| format!("write member manifest: {err}"))?;
        std::fs::write(shared.join("src/lib.rs"), "pub use std::fmt::Display;\n")
            .map_err(|err| format!("write member source: {err}"))?;
        let files: [(PathBuf, Vec<u8>); 0] = [];
        let key = || {
            WorkspaceState {
                workspace_root: &root,
                files: &files,
                cfg_features: None,
                config_text: None,
                test_intent_text: None,
                suppressions_text: None,
            }
            .cache_key()
        };
        let baseline = key();
        assert_eq!(baseline.filename(), key().filename());

        std::fs::write(shared.join("src/helper.rs"), "pub fn helper() {}\n")
            .map_err(|err| format!("write non-trait edit: {err}"))?;
        assert_eq!(
            baseline.filename(),
            key().filename(),
            "an edit that declares no trait keeps the key"
        );

        std::fs::write(
            shared.join("src/declares.rs"),
            "pub trait Display {\n    fn fmt(&self);\n}\n",
        )
        .map_err(|err| format!("write trait: {err}"))?;
        let declared = key();
        assert_ne!(
            baseline.workspace_manifests_hash,
            declared.workspace_manifests_hash
        );
        assert_ne!(baseline.filename(), declared.filename());

        std::fs::write(shared.join("Cargo.toml"), "[package]\nname = \"renamed\"\n")
            .map_err(|err| format!("change member manifest: {err}"))?;
        let renamed = key();
        assert_ne!(
            declared.workspace_manifests_hash,
            renamed.workspace_manifests_hash
        );
        assert_ne!(declared.filename(), renamed.filename());
        ignore_remove_dir_all(&base);
        Ok(())
    }

    /// (#2823) The portable identity fails closed: collected paths are
    /// root-relative by construction (the collector strips the checkout
    /// root), so a path that is still absolute means the strip missed, and
    /// the whole identity must degrade to `None` instead of hashing the
    /// root-bound absolute spelling into a supposedly portable identity.
    #[test]
    fn workspace_relative_file_identity_fails_closed_on_strip_miss() -> Result<(), String> {
        let relative_files = vec![(PathBuf::from("Cargo.toml"), b"[workspace]\n".to_vec())];
        // The plain identity accepts whatever spelling it is given (that is
        // its contract for a single live checkout).
        if workspace_file_identity(relative_files.clone()).is_none() {
            return Err("the plain identity must hash relative paths".to_string());
        }
        let portable = workspace_file_identity_portable(relative_files.clone());
        if portable != workspace_file_identity(relative_files) {
            return Err(
                "root-relative collected paths must produce the same portable and plain identities"
                    .to_string(),
            );
        }
        // An absolute collected path — the strip-miss shape — must NOT fall
        // back to an absolute-path identity: the whole computation degrades.
        let strip_missed_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("strip-miss")
            .join("Cargo.toml");
        if !strip_missed_path.is_absolute() {
            return Err("the strip-miss fixture must be absolute on this platform".to_string());
        }
        let strip_missed = vec![(strip_missed_path, b"[workspace]\n".to_vec())];
        if workspace_file_identity_portable(strip_missed.clone()).is_some() {
            return Err(
                "a still-absolute collected path must degrade the portable identity to None, not an absolute-path identity"
                    .to_string(),
            );
        }
        if workspace_file_identity_portable(strip_missed.clone())
            == workspace_file_identity(strip_missed)
        {
            return Err(
                "a strip miss must not silently reproduce the absolute-path identity".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn workspace_portable_identity_ignores_crlf_line_ending_spelling() -> Result<(), String> {
        let canonical = vec![(
            PathBuf::from("Cargo.toml"),
            b"[workspace]\nmembers = [\"crates/app\"]\n# trailing comment\n".to_vec(),
        )];
        let mixed = vec![(
            PathBuf::from("Cargo.toml"),
            b"[workspace]\r\nmembers = [\"crates/app\"]\r\n# trailing comment\r\n".to_vec(),
        )];
        if workspace_file_identity_portable(canonical) == workspace_file_identity_portable(mixed) {
            return Ok(());
        }
        Err("portable workspace identities must ignore CRLF versus LF spelling".to_string())
    }

    #[test]
    fn workspace_portable_identity_does_not_collide_lone_cr_with_lf() -> Result<(), String> {
        let lf = vec![(PathBuf::from("Cargo.toml"), b"[workspace]\n".to_vec())];
        let lone_cr = vec![(PathBuf::from("Cargo.toml"), b"[workspace]\r".to_vec())];
        if workspace_file_identity_portable(lf) != workspace_file_identity_portable(lone_cr) {
            return Ok(());
        }
        Err("portable identities must not collapse standalone CR into LF".to_string())
    }

    #[test]
    fn given_test_file_content_changes_when_cache_key_is_built_then_classified_seam_cache_is_invalidated()
    -> Result<(), String> {
        // The cache hashes the same Rust file set fed to `build_index`
        // — production *and* test files. `ClassifiedSeam` carries
        // `TestGripEvidence` derived from test files, so a test-only
        // edit must change the key. This test pins that contract by
        // varying only a test file's content (no test_intent.toml,
        // no suppressions.toml, no production change).
        let prod = PathBuf::from("src/foo.rs");
        let prod_bytes = b"pub fn foo() -> i32 { 1 }\n".to_vec();
        let test_path = PathBuf::from("tests/foo_test.rs");

        let baseline_files = [
            (prod.clone(), prod_bytes.clone()),
            (
                test_path.clone(),
                b"#[test] fn smoke() { assert_eq!(1, 1); }\n".to_vec(),
            ),
        ];
        let baseline = WorkspaceState {
            workspace_root: Path::new("/repo"),
            files: &baseline_files,
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key();

        let updated_files = [
            (prod, prod_bytes),
            (
                test_path,
                b"#[test] fn smoke() { assert_eq!(super::foo(), 1); }\n".to_vec(),
            ),
        ];
        let updated = WorkspaceState {
            workspace_root: Path::new("/repo"),
            files: &updated_files,
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key();

        if baseline.files_content_hash == updated.files_content_hash {
            return Err(
                "test-only file content change must change files_content_hash so stale \
                 TestGripEvidence cannot survive in the cache"
                    .into(),
            );
        }
        if baseline.filename() == updated.filename() {
            return Err(
                "test-only file content change must produce a different cache filename".into(),
            );
        }
        Ok(())
    }

    #[test]
    fn given_test_intent_hash_change_when_cache_is_loaded_then_classified_seam_cache_is_invalidated()
    -> Result<(), String> {
        let baseline = WorkspaceState {
            test_intent_text: Some(""),
            ..empty_state()
        }
        .cache_key();
        let updated = WorkspaceState {
            test_intent_text: Some("[[test]] name = \"smoke\""),
            ..empty_state()
        }
        .cache_key();
        if baseline.test_intent_hash == updated.test_intent_hash {
            return Err("different test intent must produce different test_intent_hash".into());
        }
        if baseline.filename() == updated.filename() {
            return Err(
                "different test_intent_hash must produce a different cache filename".into(),
            );
        }
        Ok(())
    }

    #[test]
    fn given_suppression_hash_change_when_cache_is_loaded_then_classified_seam_cache_is_invalidated()
    -> Result<(), String> {
        let baseline = WorkspaceState {
            suppressions_text: Some(""),
            ..empty_state()
        }
        .cache_key();
        let updated = WorkspaceState {
            suppressions_text: Some("[[suppression]] kind = \"exposure_gap\""),
            ..empty_state()
        }
        .cache_key();
        if baseline.suppressions_hash == updated.suppressions_hash {
            return Err(
                "different suppressions text must produce different suppressions_hash".into(),
            );
        }
        if baseline.filename() == updated.filename() {
            return Err(
                "different suppressions_hash must produce a different cache filename".into(),
            );
        }
        Ok(())
    }

    #[test]
    fn given_oversized_cache_entry_when_loading_then_corrupt_ignored_is_reported()
    -> Result<(), String> {
        // Memory bound: a cache file above the encoded shard ceiling is
        // never allocated whole; the load degrades to a rebuild.
        let dir = isolated_dir("oversized");
        ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let path = cache.entry_path(&key);
        let oversized = vec![b'x'; CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES + 1];
        std::fs::write(&path, oversized).map_err(|err| format!("write oversized entry: {err}"))?;
        let result = match cache.load_classified_seams(&key) {
            CacheLoad::CorruptIgnored { reason } => {
                if reason.contains("exceeds") {
                    Ok(())
                } else {
                    Err(format!(
                        "oversized reason should name the byte limit, got {reason}"
                    ))
                }
            }
            other => Err(format!(
                "expected CorruptIgnored on oversized entry, got {other:?}"
            )),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    #[test]
    fn given_corrupt_cache_entry_when_loading_then_corrupt_ignored_is_reported_without_failing()
    -> Result<(), String> {
        let dir = isolated_dir("corrupt");
        ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let path = cache.entry_path(&key);
        std::fs::write(&path, b"{not valid json")
            .map_err(|err| format!("write corrupt entry: {err}"))?;
        let result = match cache.load_classified_seams(&key) {
            CacheLoad::CorruptIgnored { reason } => {
                if !reason.contains("decode failed") {
                    Err(format!(
                        "corrupt reason should explain decode failure, got {reason}"
                    ))
                } else {
                    Ok(())
                }
            }
            other => Err(format!(
                "expected CorruptIgnored on bad json, got {other:?}"
            )),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    #[test]
    fn given_envelope_key_mismatch_when_loading_then_miss_is_returned_without_failing()
    -> Result<(), String> {
        let dir = isolated_dir("keymismatch");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key_a = WorkspaceState {
            cfg_features: Some("a"),
            ..empty_state()
        }
        .cache_key();
        let key_b = WorkspaceState {
            cfg_features: Some("b"),
            ..empty_state()
        }
        .cache_key();
        cache
            .store_classified_seams_with_limit(
                &key_a,
                &[sample_classified()],
                None,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )
            .map_err(|err| format!("store under key_a: {err}"))?;
        // Write key_a's envelope under key_b's filename — simulates a
        // hash collision or stale entry.
        let envelope = CacheEnvelope::new(key_a.clone(), vec![sample_classified()], None);
        std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
        let bytes = codec::encode(&envelope)?;
        std::fs::write(cache.entry_path(&key_b), bytes)
            .map_err(|err| format!("write under wrong filename: {err}"))?;
        let result = match cache.load_classified_seams(&key_b) {
            CacheLoad::Miss => Ok(()),
            other => Err(format!(
                "expected Miss when envelope key mismatches request, got {other:?}"
            )),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    #[test]
    fn given_file_facts_cached_when_loading_same_file_bytes_then_hit_is_returned()
    -> Result<(), String> {
        let dir = isolated_dir("file-facts-warm");
        ignore_remove_dir_all(&dir);
        let cache = RepoFileFactCache::at_dir(dir.clone());
        let path = PathBuf::from("src/lib.rs");
        let key = RepoFileFactCacheKey::new(&path, b"pub fn cached() {}\n");
        let facts = FileFacts {
            path: path.clone(),
            source: "pub fn cached() {}\n".into(),
            ..FileFacts::default()
        };

        cache
            .store_file_facts(&key, &facts)
            .map_err(|err| format!("store file facts should succeed: {err}"))?;

        let result = match cache.load_file_facts(&key) {
            CacheLoad::Hit(loaded) => {
                if loaded != facts {
                    Err("loaded file facts should match stored facts".to_string())
                } else {
                    Ok(())
                }
            }
            other => Err(format!("expected file fact cache hit, got {other:?}")),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    #[test]
    fn given_file_content_changes_when_file_facts_load_then_miss_is_returned() -> Result<(), String>
    {
        let dir = isolated_dir("file-facts-invalidates");
        ignore_remove_dir_all(&dir);
        let cache = RepoFileFactCache::at_dir(dir.clone());
        let path = PathBuf::from("src/lib.rs");
        let original_key = RepoFileFactCacheKey::new(&path, b"pub fn cached() -> i32 { 1 }\n");
        let changed_key = RepoFileFactCacheKey::new(&path, b"pub fn cached() -> i32 { 2 }\n");
        let facts = FileFacts {
            path: path.clone(),
            source: "pub fn cached() -> i32 { 1 }\n".into(),
            ..FileFacts::default()
        };

        cache
            .store_file_facts(&original_key, &facts)
            .map_err(|err| format!("store original file facts: {err}"))?;
        if !cache.known_file_paths().contains(&path) {
            return Err("changed content should identify a prior same-path version".to_string());
        }

        let result = match cache.load_file_facts(&changed_key) {
            CacheLoad::Miss => Ok(()),
            other => Err(format!(
                "expected Miss after file content change, got {other:?}"
            )),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    // #4918: on Windows, a read routed through a file component decodes as
    // `NotFound` — the same kind as an absent entry — so a cache base that
    // is a regular file silenced the once-per-build warning entirely. These
    // tests pin the positive base probe without depending on errno mapping,
    // so they pass identically on every platform.
    #[test]
    fn given_cache_base_is_a_regular_file_when_loading_file_facts_then_reason_names_the_condition()
    -> Result<(), String> {
        let dir = isolated_dir("file-facts-base-is-file");
        ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("fixture setup failed: {err}"))?;
        let base = dir.join("cache-is-a-file");
        std::fs::write(&base, "not a directory\n")
            .map_err(|err| format!("fixture setup failed: {err}"))?;
        let cache = RepoFileFactCache::at_dir(base.clone());
        let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"fn main() {}");

        let result = match cache.load_file_facts(&key) {
            CacheLoad::CorruptIgnored { reason } => {
                let expected = format!("cache dir is not a directory: {}", base.display());
                if reason == expected {
                    Ok(())
                } else {
                    Err(format!("unexpected unusable-base reason: {reason}"))
                }
            }
            other => Err(format!(
                "expected CorruptIgnored for a regular-file cache base, got {other:?}"
            )),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    #[test]
    fn given_missing_cache_base_when_loading_file_facts_then_stays_silent_miss()
    -> Result<(), String> {
        // The discriminator must fire only for an existing non-directory
        // base: the ordinary missing-directory case keeps the silent-Miss
        // behavior and must not feed the cache warning.
        let base = isolated_dir("file-facts-base-absent");
        ignore_remove_dir_all(&base);
        let cache = RepoFileFactCache::at_dir(base);
        let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"fn main() {}");

        match cache.load_file_facts(&key) {
            CacheLoad::Miss => Ok(()),
            other => Err(format!(
                "expected silent Miss on an absent cache base, got {other:?}"
            )),
        }
    }

    #[test]
    fn file_fact_cache_stats_status_label_is_trace_safe() {
        let stats = FileFactCacheStats {
            hits: 2,
            misses: 3,
            corrupt_ignored: 1,
            stores: 3,
            store_errors: 0,
            invalidated_files: BTreeSet::new(),
            store_failures: Vec::new(),
            store_failures_dropped: 0,
        };
        assert_eq!(
            stats.status_label(),
            "hits_2_misses_3_corrupt_1_store_errors_0"
        );
    }

    #[test]
    fn store_failure_row_names_path_stage_and_error() -> Result<(), String> {
        // Deterministic cross-platform store failure: the cache dir sits
        // under a regular file, so directory creation cannot succeed.
        let dir = isolated_dir("store-failure-row");
        ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("fixture setup failed: {err}"))?;
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, b"not a directory")
            .map_err(|err| format!("fixture setup failed: {err}"))?;
        let cache = RepoFileFactCache::at_dir(blocker.join("entries"));
        let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"fn main() {}");
        let error = match cache.store_file_facts(&key, &FileFacts::default()) {
            Ok(()) => return Err("store under a file path should fail".to_string()),
            Err(error) => error,
        };
        assert_eq!(
            error.stage,
            FileFactStoreStage::CreateDir,
            "dir creation is the failing stage: {error:?}"
        );
        assert!(
            error
                .message
                .starts_with("create file fact cache dir failed:"),
            "unexpected error vocabulary: {error:?}"
        );
        let mut stats = FileFactCacheStats::default();
        stats.record_store_failure(PathBuf::from("src/lib.rs"), error);
        assert_eq!(stats.store_errors, 1);
        assert_eq!(stats.store_failures.len(), 1);
        let row = &stats.store_failures[0];
        assert_eq!(row.path, PathBuf::from("src/lib.rs"));
        assert_eq!(row.stage, "create_dir");
        assert!(
            row.error.starts_with("create file fact cache dir failed:"),
            "row must carry the error text: {row:?}"
        );
        assert!(stats.status_label().ends_with("store_errors_1"));
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    /// #9633 (audit F-C4-4): a file where the entry directory should be is a
    /// missing entry for the read, not corrupt data; the failed write is the
    /// one reported store failure.
    #[test]
    fn read_through_file_component_is_miss_and_write_is_the_store_failure() -> Result<(), String> {
        let dir = isolated_dir("read-through-file");
        ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("fixture setup failed: {err}"))?;
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, b"not a directory")
            .map_err(|err| format!("fixture setup failed: {err}"))?;
        let cache = RepoFileFactCache::at_dir(blocker.join("entries"));
        let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"fn main() {}");
        match cache.load_file_facts(&key) {
            CacheLoad::Miss => {}
            CacheLoad::CorruptIgnored { reason } => {
                return Err(format!("read through a file counted as corrupt: {reason}"));
            }
            CacheLoad::Hit(_) => return Err("unexpected hit".to_string()),
        }
        let error = match cache.store_file_facts(&key, &FileFacts::default()) {
            Ok(()) => return Err("store under a file path should fail".to_string()),
            Err(error) => error,
        };
        assert_eq!(error.stage, FileFactStoreStage::CreateDir);
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn store_failure_rows_bound_overflow_with_count() {
        let mut stats = FileFactCacheStats::default();
        for index in 0..(MAX_STORE_FAILURE_ROWS + 5) {
            stats.record_store_failure(
                PathBuf::from(format!("src/file{index}.rs")),
                FileFactStoreError {
                    stage: FileFactStoreStage::Write,
                    message: format!("write failure {index}"),
                },
            );
        }
        assert_eq!(stats.store_errors, MAX_STORE_FAILURE_ROWS + 5);
        assert_eq!(stats.store_failures.len(), MAX_STORE_FAILURE_ROWS);
        assert_eq!(stats.store_failures_dropped, 5);
        assert_eq!(
            stats.store_failures[0].path,
            PathBuf::from("src/file0.rs"),
            "retained rows stay in encounter order"
        );
    }

    #[test]
    fn store_stage_labels_are_stable() {
        assert_eq!(FileFactStoreStage::CreateDir.as_str(), "create_dir");
        assert_eq!(FileFactStoreStage::Encode.as_str(), "encode");
        assert_eq!(FileFactStoreStage::Write.as_str(), "write");
        assert_eq!(
            FileFactStoreStage::ClassifiedSeamStore.as_str(),
            "classified_seam_store"
        );
        assert_eq!(
            FileFactStoreStage::CorpusFingerprintStore.as_str(),
            "corpus_fingerprint_store"
        );
    }

    #[test]
    fn store_error_renders_as_bare_message_for_legacy_callers() {
        let error = FileFactStoreError {
            stage: FileFactStoreStage::Encode,
            message: "encode file facts failed: boom".to_string(),
        };
        assert_eq!(error.to_string(), "encode file facts failed: boom");
        let rendered: String = error.into();
        assert_eq!(rendered, "encode file facts failed: boom");
    }

    #[test]
    fn cache_base_dir_returns_default_when_env_is_unset() {
        let root = PathBuf::from("/some/workspace");
        let result = cache_base_dir_from_env(&root, Err(std::env::VarError::NotPresent));
        assert_eq!(
            result,
            root.join("target").join("ripr").join("cache"),
            "unset env must return default cache base"
        );
    }

    #[test]
    fn cache_base_dir_returns_default_when_env_is_empty() {
        let root = PathBuf::from("/some/workspace");
        let result = cache_base_dir_from_env(&root, Ok(String::new()));
        assert_eq!(
            result,
            root.join("target").join("ripr").join("cache"),
            "empty RIPR_CACHE_DIR must return default cache base"
        );
    }

    #[test]
    fn cache_base_dir_returns_env_value_when_set() {
        let root = PathBuf::from("/some/workspace");
        let override_dir = "/tmp/my-ripr-cache";
        let result = cache_base_dir_from_env(&root, Ok(override_dir.to_string()));
        assert_eq!(
            result,
            PathBuf::from(override_dir),
            "non-empty RIPR_CACHE_DIR must override the default cache base"
        );
    }

    #[test]
    fn cache_base_dir_trims_whitespace_from_env_value() {
        let root = PathBuf::from("/some/workspace");
        let result = cache_base_dir_from_env(&root, Ok("  /tmp/trimmed-cache  ".to_string()));
        assert_eq!(
            result,
            PathBuf::from("/tmp/trimmed-cache"),
            "RIPR_CACHE_DIR value must be trimmed before use"
        );
    }

    /// Tiny non-crypto unique-ish suffix for tempdir naming. Avoids
    /// depending on `tempfile` and avoids tests racing each other when
    /// run with `--test-threads`.
    fn uuid_like() -> String {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{}-{:x}", std::process::id(), nanos)
    }

    // ---- module-tree scan bundle (#9794) ----------------------------------

    fn sample_module_tree_scans() -> BTreeMap<String, RustModuleTreeScan> {
        let text = "mod a;\n";
        let scan = crate::analysis::syntax::rust_module_tree_scan(text);
        BTreeMap::from([(module_tree_scan_key(text), scan)])
    }

    #[test]
    fn module_tree_scan_bundle_round_trips_and_keys_by_exact_content() -> Result<(), String> {
        let dir = isolated_dir("module-tree-scans-round-trip");
        ignore_remove_dir_all(&dir);
        let cache = RepoModuleTreeScanCache::at_dir(dir.clone());
        assert!(cache.load().is_empty(), "a cold bundle reads as empty");
        let scans = sample_module_tree_scans();
        cache.store(&scans)?;
        assert_eq!(cache.load(), scans);
        let stored = module_tree_scan_key("mod a;\n");
        assert!(cache.load().contains_key(&stored));
        assert!(!cache.load().contains_key(&module_tree_scan_key("mod b;\n")));
        assert_ne!(
            module_tree_scan_key("mod a;\n"),
            module_tree_scan_key("mod a;\n\n"),
            "length is part of the key"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn module_tree_scan_bundle_that_fails_its_digest_or_build_reads_as_empty() -> Result<(), String>
    {
        let dir = isolated_dir("module-tree-scans-tampered");
        ignore_remove_dir_all(&dir);
        let cache = RepoModuleTreeScanCache::at_dir(dir.clone());
        cache.store(&sample_module_tree_scans())?;
        let path = cache.entry_path();
        let original = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;

        let edited = original.replace("\"name\":\"a\"", "\"name\":\"forged\"");
        assert_ne!(edited, original, "control: the edit applied");
        std::fs::write(&path, &edited).map_err(|error| error.to_string())?;
        assert!(cache.load().is_empty(), "edited body fails its digest");

        let other_build =
            original.replace(crate::build_identity::cache_identity(), "some-other-build");
        assert_ne!(other_build, original, "control: the identity applied");
        std::fs::write(&path, other_build).map_err(|error| error.to_string())?;
        assert!(
            cache.load().is_empty(),
            "another build's bundle is not served"
        );

        std::fs::write(&path, b"{not json").map_err(|error| error.to_string())?;
        assert!(cache.load().is_empty(), "undecodable bundle reads as empty");
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn module_tree_scan_bundle_above_the_byte_ceiling_reads_as_empty() -> Result<(), String> {
        // Memory bound: a bundle file above the load ceiling is never
        // allocated whole; the load degrades to a cold rebuild. Trailing
        // spaces keep the oversized file decodable, so only the byte
        // ceiling can explain an empty read.
        let dir = isolated_dir("module-tree-scans-oversized");
        ignore_remove_dir_all(&dir);
        let cache = RepoModuleTreeScanCache::at_dir(dir.clone());
        let scans = sample_module_tree_scans();
        cache.store(&scans)?;
        assert_eq!(cache.load(), scans, "control: the stored bundle loads");

        let path = cache.entry_path();
        let mut bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
        let ceiling = module_tree_scan_cache_max_bytes()
            .map_err(|error| format!("ceiling must resolve: {error}"))?;
        if bytes.len() > ceiling {
            return Err("control: stored bundle already exceeds the ceiling".to_string());
        }
        bytes.resize(ceiling + 1, b' ');
        std::fs::write(&path, &bytes).map_err(|error| error.to_string())?;
        assert!(
            cache.load().is_empty(),
            "a bundle above the byte ceiling reads as empty, not allocated whole"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    // ---- cache envelope + limit_info round-trip tests (Slice B) -----------

    #[test]
    fn cache_envelope_with_limit_info_round_trips() -> Result<(), String> {
        let dir = isolated_dir("envelope-limit-info");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified()];
        let limit_info = CachedSeamLimitInfo {
            analyzed: 1,
            total: 5,
            source: SeamLimitSource::Configured,
        };
        cache
            .store_classified_seams_with_limit(
                &key,
                &seams,
                Some(&limit_info),
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )
            .map_err(|err| format!("store with limit_info should succeed: {err}"))?;

        let result = match cache.load_classified_seams(&key) {
            CacheLoad::Hit((loaded, loaded_limit)) => {
                if loaded.len() != seams.len() {
                    Err(format!(
                        "seam count mismatch: {} vs {}",
                        loaded.len(),
                        seams.len()
                    ))
                } else {
                    match loaded_limit {
                        None => Err("expected Some(limit_info) on hit, got None".to_string()),
                        Some(li) => {
                            if li.analyzed != limit_info.analyzed {
                                Err(format!(
                                    "analyzed mismatch: {} vs {}",
                                    li.analyzed, limit_info.analyzed
                                ))
                            } else if li.total != limit_info.total {
                                Err(format!(
                                    "total mismatch: {} vs {}",
                                    li.total, limit_info.total
                                ))
                            } else if li.source.as_str() != limit_info.source.as_str() {
                                Err(format!(
                                    "source mismatch: {} vs {}",
                                    li.source.as_str(),
                                    limit_info.source.as_str()
                                ))
                            } else {
                                Ok(())
                            }
                        }
                    }
                }
            }
            other => Err(format!("expected Hit with limit_info, got {other:?}")),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    #[test]
    fn cache_envelope_missing_limit_info_field_deserializes_as_none() -> Result<(), String> {
        // Simulate a pre-Slice-B cache file (no `seam_limit_info` field):
        // it should deserialize cleanly with seam_limit_info = None.
        let dir = isolated_dir("envelope-compat");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified()];

        // Store normally (no limit_info → None).
        cache
            .store_classified_seams_with_limit(
                &key,
                &seams,
                None,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )
            .map_err(|err| format!("store: {err}"))?;

        // Load the raw JSON and strip out the seam_limit_info key to simulate
        // an old cache entry that never had the field.
        let entry_path = cache.entry_path(&key);
        let raw = std::fs::read(&entry_path).map_err(|err| format!("read entry: {err}"))?;
        let mut json_val: serde_json::Value =
            serde_json::from_slice(&raw).map_err(|err| format!("parse entry: {err}"))?;
        json_val
            .as_object_mut()
            .map(|m| m.remove("seam_limit_info"));
        let rewritten = serde_json::to_vec(&json_val).map_err(|err| format!("re-encode: {err}"))?;
        std::fs::write(&entry_path, rewritten).map_err(|err| format!("rewrite: {err}"))?;

        let result = match cache.load_classified_seams(&key) {
            CacheLoad::Hit((_, limit_info)) => {
                if limit_info.is_some() {
                    Err(format!(
                        "old cache entry without seam_limit_info should deserialize as None, got {limit_info:?}"
                    ))
                } else {
                    Ok(())
                }
            }
            other => Err(format!("expected Hit on compat cache entry, got {other:?}")),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    #[test]
    fn complete_run_stores_none_limit_info_in_envelope() -> Result<(), String> {
        let dir = isolated_dir("envelope-complete");
        ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let key = empty_state().cache_key();
        let seams = vec![sample_classified()];

        cache
            .store_classified_seams_with_limit(
                &key,
                &seams,
                None,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )
            .map_err(|err| format!("store complete: {err}"))?;

        let result = match cache.load_classified_seams(&key) {
            CacheLoad::Hit((_, None)) => Ok(()),
            CacheLoad::Hit((_, Some(info))) => Err(format!(
                "complete run should return None limit_info, got analyzed={} total={}",
                info.analyzed, info.total
            )),
            other => Err(format!("expected Hit on complete cache, got {other:?}")),
        };
        ignore_remove_dir_all(&dir);
        result
    }

    // ---- corpus fingerprint cache tests (issue #2108) -------------------

    fn write_corpus_file(root: &Path, relative: &str, content: &str) -> Result<PathBuf, String> {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("mkdir: {err}"))?;
        }
        std::fs::write(&path, content).map_err(|err| format!("write {relative}: {err}"))?;
        Ok(PathBuf::from(relative))
    }

    #[cfg(unix)]
    fn recorded_stat_witness() -> StatWitness {
        StatWitness {
            modified: std::time::Duration::new(1_700_000_000, 123),
            len: 38,
            ctime: 1_700_000_001,
            ctime_nsec: 456,
            device: 7,
            inode: 11,
        }
    }

    #[cfg(unix)]
    fn assert_recorded_stat_identity_misses_cache(
        label: &str,
        replacement: StatWitness,
    ) -> Result<(), String> {
        let before = recorded_stat_witness();
        let path = Path::new("src/lib.rs");
        assert_eq!(
            before.entry(path),
            concat!(
                "src/lib.rs\0",
                "1700000000\0",
                "123\0",
                "38\0",
                "1700000001\0",
                "456\0",
                "7\0",
                "11"
            ),
            "the schema 0.4 tuple encoding must remain byte-identical"
        );
        assert_eq!(
            (before.modified, before.len, before.ctime, before.ctime_nsec),
            (
                replacement.modified,
                replacement.len,
                replacement.ctime,
                replacement.ctime_nsec
            ),
            "recorded replacement must preserve every legacy stat field"
        );
        let original = hash_stat_entries(vec![before.entry(path)]);
        let replaced = hash_stat_entries(vec![replacement.entry(path)]);
        let dir = isolated_dir(label);
        ignore_remove_dir_all(&dir);
        let cache = RepoCorpusFingerprintCache::at_dir(dir.join("cache"));
        cache.store(&dir, &original, "original-content-hash")?;
        assert_eq!(
            cache.lookup(&dir, &original).as_deref(),
            Some("original-content-hash"),
            "the real cache producer must first admit the original mapping"
        );
        assert_eq!(
            cache.lookup(&dir, &replaced),
            None,
            "replacement identity must not select the prior content hash"
        );
        assert_ne!(original, replaced);
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn stat_identity_recorded_device_change_misses_prior_cache() -> Result<(), String> {
        assert_recorded_stat_identity_misses_cache(
            "fingerprint-recorded-device",
            StatWitness {
                device: 8,
                ..recorded_stat_witness()
            },
        )
    }

    #[cfg(unix)]
    #[test]
    fn stat_identity_recorded_inode_change_misses_prior_cache() -> Result<(), String> {
        assert_recorded_stat_identity_misses_cache(
            "fingerprint-recorded-inode",
            StatWitness {
                inode: 12,
                ..recorded_stat_witness()
            },
        )
    }

    #[cfg(unix)]
    #[test]
    fn stat_identity_live_extraction_and_corpus_route_match_raw_metadata() -> Result<(), String> {
        use std::os::unix::fs::MetadataExt;

        let dir = isolated_dir("fingerprint-raw-stat-route");
        ignore_remove_dir_all(&dir);
        let files = [
            write_corpus_file(&dir, "src/b.rs", "pub fn b() {}\n")?,
            write_corpus_file(&dir, "src/a.rs", "pub fn a() {}\n")?,
        ];
        let mut raw_entries = Vec::new();
        let mut identities = Vec::new();
        for path in &files {
            let metadata = std::fs::metadata(dir.join(path)).map_err(|err| err.to_string())?;
            let extracted = StatWitness::from_metadata(&metadata).ok_or("extract stat witness")?;
            let identity = (metadata.dev(), metadata.ino());
            assert_eq!((extracted.device, extracted.inode), identity);
            identities.push(identity);
            // Independent expectation: do not use StatWitness extraction,
            // entry encoding or hash_stat_entries to construct these bytes.
            let modified = metadata
                .modified()
                .map_err(|err| err.to_string())?
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|err| err.to_string())?;
            raw_entries.push(format!(
                "{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\n",
                path.to_string_lossy().replace('\\', "/"),
                modified.as_secs(),
                modified.subsec_nanos(),
                metadata.len(),
                metadata.ctime(),
                metadata.ctime_nsec(),
                metadata.dev(),
                metadata.ino()
            ));
        }
        assert_ne!(
            identities[0], identities[1],
            "two real files must have distinct identities"
        );
        raw_entries.sort();
        assert_eq!(
            corpus_fingerprint(&dir, &files),
            Some(hash_str(&raw_entries.concat())),
            "the production corpus route must consume the raw stat tuple"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    /// Rewrite `path` with identical content until the inode change time
    /// advances, so subsequent ctime assertions hold on filesystems with
    /// coarse timestamp granularity (~1ms is common; some fuse/overlay or
    /// FAT-like filesystems are coarser). Bounded so a filesystem that
    /// never bumps ctime fails the test loudly instead of hanging.
    #[cfg(unix)]
    fn wait_for_ctime_tick(path: &Path) -> Result<(), String> {
        use std::os::unix::fs::MetadataExt;
        let reference = std::fs::metadata(path)
            .map(|m| (m.ctime(), m.ctime_nsec()))
            .map_err(|err| format!("stat ctime: {err}"))?;
        let content = std::fs::read(path).map_err(|err| format!("read for tick: {err}"))?;
        for _ in 0..1_000 {
            std::fs::write(path, &content).map_err(|err| format!("tick rewrite: {err}"))?;
            let current = std::fs::metadata(path)
                .map(|m| (m.ctime(), m.ctime_nsec()))
                .map_err(|err| format!("stat ctime: {err}"))?;
            if current != reference {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        Err("filesystem ctime never advanced; ctime assertions cannot run here".to_string())
    }

    #[test]
    fn corpus_fingerprint_is_stable_for_unchanged_files() -> Result<(), String> {
        let dir = isolated_dir("fingerprint-stable");
        ignore_remove_dir_all(&dir);
        let a = write_corpus_file(&dir, "src/a.rs", "pub fn a() -> i32 { 1 }\n")?;
        let b = write_corpus_file(&dir, "src/b.rs", "pub fn b() -> i32 { 2 }\n")?;

        let first = corpus_fingerprint(&dir, &[a.clone(), b.clone()]);
        let second = corpus_fingerprint(&dir, &[b, a]);
        assert_eq!(
            first, second,
            "fingerprint must not depend on discovery order"
        );
        #[cfg(unix)]
        assert!(
            first.is_some(),
            "unix carries the ctime content-change witness, so a stat-able corpus must sign"
        );
        #[cfg(not(unix))]
        assert!(
            first.is_none(),
            "#3848: with no content-change witness no signature may be produced at all"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    /// Signature drift is only a subject where a signature is produced at
    /// all. Non-unix platforms are covered by
    /// `corpus_fingerprint_is_none_without_a_content_change_witness`,
    /// which asserts the stronger property that no signature exists there
    /// (issue #3848).
    #[cfg(unix)]
    #[test]
    fn corpus_fingerprint_changes_with_size_or_mtime_or_path_set() -> Result<(), String> {
        let dir = isolated_dir("fingerprint-drift");
        ignore_remove_dir_all(&dir);
        let a = write_corpus_file(&dir, "src/a.rs", "pub fn a() -> i32 { 1 }\n")?;
        let baseline = corpus_fingerprint(&dir, std::slice::from_ref(&a))
            .ok_or("baseline fingerprint should compute")?;

        // Size change (mtime preserved via set_modified): must invalidate.
        let original_mtime = std::fs::metadata(dir.join(&a))
            .and_then(|m| m.modified())
            .map_err(|err| format!("stat mtime: {err}"))?;
        std::fs::write(dir.join(&a), "pub fn a() -> i32 { 12345 }\n// padding\n")
            .map_err(|err| format!("rewrite: {err}"))?;
        let file = std::fs::File::options()
            .write(true)
            .open(dir.join(&a))
            .map_err(|err| format!("open for set_modified: {err}"))?;
        file.set_modified(original_mtime)
            .map_err(|err| format!("set_modified: {err}"))?;
        let size_changed = corpus_fingerprint(&dir, std::slice::from_ref(&a))
            .ok_or("size-changed fingerprint should compute")?;
        assert_ne!(
            baseline, size_changed,
            "size change with preserved mtime must change the fingerprint"
        );

        // Same size, bumped mtime: must invalidate. The ctime tick wait
        // first guarantees the unix ctime has advanced even on filesystems
        // with coarse timestamp granularity, so the unix assertion below
        // is deterministic.
        #[cfg(unix)]
        wait_for_ctime_tick(&dir.join(&a))?;
        std::fs::write(dir.join(&a), "pub fn a() -> i32 { 1 }\n")
            .map_err(|err| format!("restore: {err}"))?;
        let restored = corpus_fingerprint(&dir, std::slice::from_ref(&a))
            .ok_or("restored fingerprint should compute")?;
        assert_ne!(
            size_changed, restored,
            "restoring the original content changes the size back"
        );
        let file = std::fs::File::options()
            .write(true)
            .open(dir.join(&a))
            .map_err(|err| format!("open for set_modified: {err}"))?;
        file.set_modified(original_mtime)
            .map_err(|err| format!("set_modified: {err}"))?;
        let restored_signature = corpus_fingerprint(&dir, std::slice::from_ref(&a))
            .ok_or("restored-signature fingerprint should compute")?;
        assert_ne!(
            baseline, restored_signature,
            "unix: the rewrites above bumped ctime, so restoring content + mtime must NOT reproduce the baseline fingerprint"
        );

        // Path-set change: must invalidate.
        let b = write_corpus_file(&dir, "src/b.rs", "pub fn b() -> i32 { 2 }\n")?;
        let with_b = corpus_fingerprint(&dir, &[a.clone(), b])
            .ok_or("two-file fingerprint should compute")?;
        assert_ne!(
            baseline, with_b,
            "adding a file must change the fingerprint"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    /// Unix hardening (codex P2 on #2175): a same-size content rewrite
    /// with the mtime explicitly restored — exactly what `rsync -a`,
    /// `cp --preserve=timestamps`, or an archive extractor does — bumps
    /// the inode change time, so the fingerprint must change.
    #[cfg(unix)]
    #[test]
    fn corpus_fingerprint_unix_ctime_invalidates_mtime_preserving_rewrite() -> Result<(), String> {
        let dir = isolated_dir("fingerprint-ctime");
        ignore_remove_dir_all(&dir);
        let a = write_corpus_file(&dir, "src/a.rs", "pub fn a() -> i32 { 1 }\n")?;
        let baseline = corpus_fingerprint(&dir, std::slice::from_ref(&a))
            .ok_or("baseline fingerprint should compute")?;

        let original_mtime = std::fs::metadata(dir.join(&a))
            .and_then(|m| m.modified())
            .map_err(|err| format!("stat mtime: {err}"))?;
        // Guarantee at least one filesystem timestamp tick has elapsed so
        // the rewrite below bumps ctime even on coarse-granularity
        // filesystems; the helper rewrites identical bytes, so only the
        // signature — never the content — is affected.
        wait_for_ctime_tick(&dir.join(&a))?;
        // Same length, different bytes — mtime and size preserved.
        std::fs::write(dir.join(&a), "pub fn a() -> i32 { 2 }\n")
            .map_err(|err| format!("rewrite: {err}"))?;
        let file = std::fs::File::options()
            .write(true)
            .open(dir.join(&a))
            .map_err(|err| format!("open for set_modified: {err}"))?;
        file.set_modified(original_mtime)
            .map_err(|err| format!("set_modified: {err}"))?;

        let after = corpus_fingerprint(&dir, std::slice::from_ref(&a))
            .ok_or("post-rewrite fingerprint should compute")?;
        assert_ne!(
            baseline, after,
            "unix ctime must invalidate the fingerprint on a same-size rewrite with restored mtime"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    /// Issue #3848: on a platform with no content-change witness the
    /// aggregate stat shortcut is refused outright, so the exact edit that
    /// defeated it — same byte length, modification time restored — cannot
    /// reproduce a signature, because no signature is produced at all.
    /// Nothing can then be looked up from or stored into the mapping.
    ///
    /// This is the platform-side regression lock. It executes only on the
    /// affected platform (native Windows CI); a Linux pass proves nothing
    /// about it and must not be reported as covering this case.
    #[cfg(not(unix))]
    #[test]
    fn corpus_fingerprint_is_none_without_a_content_change_witness() -> Result<(), String> {
        let dir = isolated_dir("fingerprint-no-witness");
        ignore_remove_dir_all(&dir);
        let a = write_corpus_file(&dir, "src/a.rs", "pub fn a() -> i32 { 1 }\n")?;

        // The corpus is ordinary and fully stat-able: every `None` below is
        // the platform rule, not a stat failure.
        let metadata = std::fs::metadata(dir.join(&a)).map_err(|err| format!("stat: {err}"))?;
        let original_mtime = metadata
            .modified()
            .map_err(|err| format!("stat mtime: {err}"))?;
        let original_len = metadata.len();
        assert_eq!(
            corpus_fingerprint(&dir, std::slice::from_ref(&a)),
            None,
            "no content-change witness: a stat-able corpus must still refuse to sign"
        );

        // Same length, different bytes, modification time restored.
        std::fs::write(dir.join(&a), "pub fn a() -> i32 { 2 }\n")
            .map_err(|err| format!("rewrite: {err}"))?;
        let file = std::fs::File::options()
            .write(true)
            .open(dir.join(&a))
            .map_err(|err| format!("open for set_modified: {err}"))?;
        file.set_modified(original_mtime)
            .map_err(|err| format!("set_modified: {err}"))?;
        drop(file);

        // Assert the observed filesystem state really is the trap case
        // rather than assuming `set_modified` took effect.
        let after = std::fs::metadata(dir.join(&a)).map_err(|err| format!("re-stat: {err}"))?;
        assert_eq!(
            after.len(),
            original_len,
            "the edit must preserve length for this to be the stale-reuse case"
        );
        assert_eq!(
            after
                .modified()
                .map_err(|err| format!("re-stat mtime: {err}"))?,
            original_mtime,
            "the edit must restore mtime for this to be the stale-reuse case"
        );

        assert_eq!(
            corpus_fingerprint(&dir, std::slice::from_ref(&a)),
            None,
            "#3848: the same-length mtime-restoring edit must not reproduce a reusable signature"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn corpus_fingerprint_lookup_detailed_names_the_miss_kind() -> Result<(), String> {
        // Issue #3859: the warm no-impact fast path needs more than
        // hit/miss — a cold cache, a corrupt entry, and an incompatible
        // entry each trace a different fallback reason. Fabricated
        // fingerprints keep this platform-independent.
        let dir = isolated_dir("fingerprint-lookup-kind");
        ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
        let cache = RepoCorpusFingerprintCache::at_dir(dir.join("cache"));
        let fingerprint = "0123456789abcdef";
        assert_eq!(
            cache.lookup_detailed(&dir, fingerprint),
            CorpusFingerprintLookup::Missing,
            "absent entry must report Missing"
        );
        cache
            .store(&dir, fingerprint, "hash-of-contents")
            .map_err(|err| format!("store: {err}"))?;
        assert_eq!(
            cache.lookup_detailed(&dir, fingerprint),
            CorpusFingerprintLookup::Hit("hash-of-contents".to_owned()),
            "compatible entry must report Hit"
        );
        assert_eq!(
            cache.lookup(&dir, fingerprint),
            Some("hash-of-contents".to_owned()),
            "lookup must keep delegating Hit to Some"
        );
        assert_eq!(
            cache.lookup(&dir, "other-fingerprint"),
            None,
            "lookup must keep degrading every non-hit to None"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn corpus_fingerprint_lookup_detailed_rejects_undecodable_entry() -> Result<(), String> {
        let dir = isolated_dir("fingerprint-lookup-corrupt");
        ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
        let cache = RepoCorpusFingerprintCache::at_dir(dir.join("cache"));
        let fingerprint = "0123456789abcdef";
        cache
            .store(&dir, fingerprint, "hash-of-contents")
            .map_err(|err| format!("store: {err}"))?;
        // Locate the single stored entry without reaching into the
        // private entry path (`at_dir` uses the given dir directly;
        // only `at` appends the schema version).
        let entry = std::fs::read_dir(dir.join("cache"))
            .map_err(|err| format!("list cache: {err}"))?
            .next()
            .ok_or("expected one stored mapping")?
            .map_err(|err| format!("entry: {err}"))?
            .path();
        std::fs::write(&entry, b"{not valid json").map_err(|err| format!("corrupt: {err}"))?;
        match cache.lookup_detailed(&dir, fingerprint) {
            CorpusFingerprintLookup::Corrupt(_) => Ok(()),
            other => Err(format!(
                "undecodable entry must report Corrupt, got {other:?}"
            )),
        }?;
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn corpus_fingerprint_lookup_detailed_rejects_foreign_root_entry() -> Result<(), String> {
        let dir = isolated_dir("fingerprint-lookup-foreign");
        ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
        let cache = RepoCorpusFingerprintCache::at_dir(dir.join("cache"));
        let fingerprint = "0123456789abcdef";
        cache
            .store(&dir, fingerprint, "hash-of-contents")
            .map_err(|err| format!("store: {err}"))?;
        let foreign = dir.join("elsewhere");
        match cache.lookup_detailed(&foreign, fingerprint) {
            CorpusFingerprintLookup::Incompatible(_) => Ok(()),
            other => Err(format!(
                "entry stored for another root must report Incompatible, got {other:?}"
            )),
        }?;
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn file_fact_cache_zero_work_reports_empty_counters() {
        let stats = FileFactCacheStats::zero_work();
        assert_eq!(
            stats.status_label(),
            "hits_0_misses_0_corrupt_0_store_errors_0",
            "zero-work state must trace as all-zero counters"
        );
        assert!(stats.invalidated_files.is_empty());
        assert!(stats.store_failures.is_empty());
        assert_eq!(stats.store_failures_dropped, 0);
    }

    #[test]
    fn corpus_fingerprint_returns_none_when_a_file_cannot_be_statted() -> Result<(), String> {
        let dir = isolated_dir("fingerprint-missing");
        ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
        let missing = PathBuf::from("src/missing.rs");
        assert_eq!(
            corpus_fingerprint(&dir, &[missing]),
            None,
            "an un-stat-able file must degrade to None, not a fabricated fingerprint"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn fingerprint_cache_roundtrip_returns_stored_hash() -> Result<(), String> {
        let dir = isolated_dir("fingerprint-roundtrip");
        ignore_remove_dir_all(&dir);
        let root = Path::new("/repo");
        let cache = RepoCorpusFingerprintCache::at_dir(dir.clone());
        cache
            .store(root, "0123456789abcdef", "fedcba9876543210")
            .map_err(|err| format!("store: {err}"))?;

        assert_eq!(
            cache.lookup(root, "0123456789abcdef"),
            Some("fedcba9876543210".to_string()),
            "lookup should return the stored aggregate hash"
        );
        assert_eq!(
            cache.lookup(root, "aaaaaaaaaaaaaaaa"),
            None,
            "a different fingerprint must miss"
        );
        assert_eq!(
            cache.lookup(Path::new("/other-repo"), "0123456789abcdef"),
            None,
            "an entry from a different workspace root must miss"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn same_key_valid_json_fingerprint_payload_edit_is_corrupt() -> Result<(), String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ripr-integrity-fingerprint-{stamp}"));
        std::fs::create_dir(&dir).map_err(|err| err.to_string())?;
        struct OwnedDirectory(PathBuf);
        impl Drop for OwnedDirectory {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _owned = OwnedDirectory(dir.clone());
        let root = Path::new("/repo");
        let cache = RepoCorpusFingerprintCache::at_dir(dir);
        cache.store(root, "original-fingerprint", "source-content-hash")?;
        let entry = cache.entry_path("original-fingerprint");
        let bytes = std::fs::read(&entry).map_err(|err| err.to_string())?;
        let mut value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
        std::fs::write(
            &entry,
            serde_json::to_vec(&value).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        if cache.lookup(root, "original-fingerprint") != Some("source-content-hash".to_owned()) {
            return Err("reformatted valid semantic body must hit".to_owned());
        }
        let original = value.clone();
        *value
            .get_mut("files_content_hash")
            .ok_or("missing semantic hash")? =
            serde_json::Value::String("fabricated-content-hash".to_owned());
        let object = original.as_object().ok_or("envelope must be object")?;
        for (key, expected) in object {
            if key != "files_content_hash" && value.get(key) != Some(expected) {
                return Err("identity/digest must remain unchanged".to_owned());
            }
        }
        std::fs::write(
            &entry,
            serde_json::to_vec(&value).map_err(|err| err.to_string())?,
        )
        .map_err(|err| err.to_string())?;
        if !matches!(
            cache.lookup_detailed(root, "original-fingerprint"),
            CorpusFingerprintLookup::Corrupt(_)
        ) {
            return Err("same-key edited aggregate hash must be typed corruption".to_owned());
        }
        if cache.lookup(root, "original-fingerprint").is_some() {
            return Err("corruption must not supply aggregate identity to caller".to_owned());
        }
        Ok(())
    }

    #[test]
    fn fingerprint_cache_store_is_atomic_and_leaves_no_temp_file() -> Result<(), String> {
        let dir = isolated_dir("fingerprint-atomic");
        ignore_remove_dir_all(&dir);
        let root = Path::new("/repo");
        let cache = RepoCorpusFingerprintCache::at_dir(dir.clone());
        cache
            .store(root, "0123456789abcdef", "fedcba9876543210")
            .map_err(|err| format!("store: {err}"))?;
        // Overwrite the same fingerprint: the mapping is replaced atomically.
        cache
            .store(root, "0123456789abcdef", "1111111111111111")
            .map_err(|err| format!("re-store: {err}"))?;

        let entries: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map_err(|err| format!("read dir: {err}"))?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<Result<_, _>>()
            .map_err(|err| format!("read entry: {err}"))?;
        assert_eq!(
            entries,
            vec![dir.join("0123456789abcdef.json")],
            "store must leave exactly one renamed entry and no temp file"
        );
        assert_eq!(
            cache.lookup(root, "0123456789abcdef"),
            Some("1111111111111111".to_string()),
            "the atomic overwrite must surface the latest mapping"
        );

        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn fingerprint_cache_lookup_ignores_corrupt_entry() -> Result<(), String> {
        let dir = isolated_dir("fingerprint-corrupt");
        ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|err| format!("mkdir: {err}"))?;
        std::fs::write(dir.join("0123456789abcdef.json"), b"{not valid json")
            .map_err(|err| format!("write corrupt entry: {err}"))?;
        let cache = RepoCorpusFingerprintCache::at_dir(dir.clone());
        assert_eq!(
            cache.lookup(Path::new("/repo"), "0123456789abcdef"),
            None,
            "a corrupt entry must degrade to a conservative miss"
        );
        ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn fingerprint_rebuilt_key_is_byte_identical_to_freshly_computed_key() -> Result<(), String> {
        let dir = isolated_dir("fingerprint-key-parity");
        ignore_remove_dir_all(&dir);
        let a = write_corpus_file(&dir, "src/a.rs", "pub fn a() -> i32 { 1 }\n")?;
        let b = write_corpus_file(&dir, "tests/b.rs", "#[test] fn t() {}\n")?;
        let files: Vec<(PathBuf, Vec<u8>)> = [a.clone(), b.clone()]
            .into_iter()
            .map(|relative| {
                std::fs::read(dir.join(&relative))
                    .map(|bytes| (relative, bytes))
                    .map_err(|err| format!("read corpus file: {err}"))
            })
            .collect::<Result<_, _>>()?;

        let state = WorkspaceState {
            workspace_root: &dir,
            files: &files,
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        };
        let fresh_key = state.cache_key();

        // Persist the mapping the cold path would store, then rebuild the
        // key the way the fingerprint fast path does — with no file bytes.
        // The signature's own value is irrelevant to key parity, so this
        // uses a literal rather than `corpus_fingerprint`: the property
        // must hold on platforms that produce no signature at all (#3848).
        let fingerprint = "0123456789abcdef";
        let _ = (&a, &b);
        let cache = RepoCorpusFingerprintCache::at_dir(dir.join("fp-cache"));
        cache
            .store(&dir, fingerprint, &fresh_key.files_content_hash)
            .map_err(|err| format!("store mapping: {err}"))?;
        let stored_hash = cache
            .lookup(&dir, fingerprint)
            .ok_or("stored mapping should load")?;
        let rebuilt_key = WorkspaceKeyContext {
            workspace_root: &dir,
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key(stored_hash);

        assert_eq!(
            fresh_key, rebuilt_key,
            "fingerprint-rebuilt key must be byte-identical to the computed key"
        );
        assert_eq!(fresh_key.filename(), rebuilt_key.filename());

        ignore_remove_dir_all(&dir);
        Ok(())
    }
}

#[cfg(test)]
mod generation_transition_tests {
    use super::*;
    use crate::analysis::syntax::RustSyntaxAdapter as _;

    fn isolated_dir(label: &str) -> PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("ripr-cache-gen-{label}-{nanos}"))
    }

    fn cfg_test_helper_source() -> &'static str {
        // The #3286 shape: a plain helper inside an inline #[cfg(test)]
        // module mediating a #[test] -> owner relation.
        "pub fn device_labels() -> Vec<&'static str> {\n  Vec::new()\n}\n\n#[cfg(test)]\nmod tests {\n  use super::*;\n\n  fn exercise_device_labels() -> Vec<&'static str> {\n    device_labels()\n  }\n\n  #[test]\n  fn helper_reaches_device_labels() {\n    let labels = exercise_device_labels();\n    assert!(labels.is_empty());\n  }\n}\n"
    }

    #[test]
    fn previous_generation_file_fact_envelope_with_identical_identity_is_a_miss()
    -> Result<(), String> {
        // #3287: seed an envelope under the previous generation with the
        // same package/path/content identity, then prove the current
        // generation cannot return it — even if the file were copied into
        // the current directory, the embedded key identity mismatches.
        let dir = isolated_dir("gen-file-fact");
        super::ignore_remove_dir_all(&dir);
        let cache = RepoFileFactCache::at_dir(dir.clone());
        let file = Path::new("src/labels.rs");
        let content = cfg_test_helper_source().as_bytes().to_vec();
        for predecessor in [
            "1.21", "1.22", "1.23", "1.24", "1.25", "1.26", "1.27", "1.37",
        ] {
            let previous_key = RepoFileFactCacheKey {
                schema_version: predecessor.to_string(),
                analyzer_version: crate::build_identity::cache_identity().to_string(),
                file_path: file.to_path_buf(),
                content_hash: content_hash_for(&content),
            };
            let previous_facts = FileFacts::default();
            cache.store_file_facts(&previous_key, &previous_facts)?;
            // The stale envelope stays on disk...
            assert!(cache.entry_path(&previous_key).exists());

            // ...but the current-generation key with identical package, path,
            // and content identity must miss.
            let current_key = RepoFileFactCacheKey::new(file, &content);
            assert_ne!(previous_key.schema_version, current_key.schema_version);
            match cache.load_file_facts(&current_key) {
                CacheLoad::Miss => {}
                other => {
                    return Err(format!(
                        "expected Miss across the generation transition, got {other:?}"
                    ));
                }
            }
            // Copied-file defense: even if the stale envelope were copied to
            // the current key's entry path, the embedded key identity inside
            // the envelope mismatches and the load still misses.
            let current_path = cache.entry_path(&current_key);
            let stale_bytes = std::fs::read(cache.entry_path(&previous_key))
                .map_err(|error| format!("read stale envelope: {error}"))?;
            if let Some(parent) = current_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create current entry dir: {error}"))?;
            }
            std::fs::write(&current_path, stale_bytes)
                .map_err(|error| format!("copy stale envelope: {error}"))?;
            match cache.load_file_facts(&current_key) {
                CacheLoad::Miss => {}
                other => {
                    return Err(format!(
                        "expected Miss for a copied previous-generation envelope, got {other:?}"
                    ));
                }
            }
            // And the stale entry itself, loaded by its own key, no longer
            // satisfies current analysis identity: it can only be reached by
            // the previous key, which current code never constructs.
            match cache.load_file_facts(&previous_key) {
                CacheLoad::Hit(_) => {}
                other => {
                    return Err(format!(
                        "seed sanity: previous key should still read its own envelope, got {other:?}"
                    ));
                }
            }
        }
        super::ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn classified_generation_before_parser_backed_shadow_facts_is_a_miss() -> Result<(), String> {
        // #3739 review (codex h6Z9w): the parser-backed shadow facts
        // (#3727 Slice A) change the shadow authority behind the
        // `SeamCalleeCall` relation and the guarded-match oracle, and the
        // classified-seam cache loads BEFORE any file-fact rebuild — a warm
        // hit returns classified seams without re-reading a single file —
        // so the file-fact generation bump alone cannot invalidate it. A
        // classified envelope seeded under the pre-#3727 1.11 generation
        // with identical identity fields must miss the current generation's
        // key, or warm workspaces would replay pre-#3727 shadow
        // classification indefinitely.
        let dir = isolated_dir("gen-shadow-facts-classified");
        super::ignore_remove_dir_all(&dir);
        let cache = RepoSeamFactCache::at_dir(dir.clone());
        let previous_key = RepoSeamCacheKey {
            schema_version: "1.11".to_string(),
            analyzer_version: crate::build_identity::cache_identity().to_string(),
            workspace_root_hash: hash_str("/ws"),
            files_content_hash: hash_str("corpus"),
            cfg_features_hash: hash_str(""),
            config_hash: hash_str(""),
            test_intent_hash: hash_str(""),
            suppressions_hash: hash_str(""),
            workspace_manifests_hash: hash_str("manifests"),
            lockfile_hash: hash_str("lock"),
            toolchain_hash: hash_str("toolchain"),
            seam_limit_key: "unlimited".to_string(),
        };
        cache.store_classified_seams_with_limit(
            &previous_key,
            &[],
            None,
            CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
        )?;
        // The stale envelope stays on disk...
        assert!(cache.entry_path(&previous_key).exists());

        // ...but the current-generation key with identical identity fields
        // must miss — through the single AND the sharded fallback path.
        let mut current_key = previous_key.clone();
        current_key.schema_version = CACHE_SCHEMA_VERSION.to_string();
        assert_ne!(previous_key.schema_version, current_key.schema_version);
        match cache.load_classified_seams_with_fallback(&current_key) {
            CacheLoad::Miss => {}
            other => {
                return Err(format!(
                    "expected Miss across the pre-#3727 classified generation, got {other:?}"
                ));
            }
        }
        match cache.load_classified_seams_with_fallback(&previous_key) {
            CacheLoad::Hit(_) => {}
            other => {
                return Err(format!(
                    "seed sanity: previous key should still read its own envelope, got {other:?}"
                ));
            }
        }
        super::ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn file_fact_generation_before_comment_masking_is_a_miss() -> Result<(), String> {
        // #3633 review (coderabbit Ltle): call and literal extraction now
        // masks comments and string contents, changing the stored
        // FileFacts.calls/literals. An envelope seeded under the 0.9
        // generation (pre-masking) must miss the current generation's key
        // with identical identity fields.
        let dir = isolated_dir("gen-masked-facts");
        super::ignore_remove_dir_all(&dir);
        let cache = RepoFileFactCache::at_dir(dir.clone());
        let file = Path::new("src/commented.rs");
        let content = "fn check() {\n    /* other_call(9); */\n    live_call(3);\n}\n"
            .as_bytes()
            .to_vec();
        let previous_key = RepoFileFactCacheKey {
            schema_version: "0.9".to_string(),
            analyzer_version: crate::build_identity::cache_identity().to_string(),
            file_path: file.to_path_buf(),
            // Production derives this field via `hash_bytes`, so the seed
            // must too: the only difference from the current key is then
            // the schema generation, making the miss prove the boundary.
            content_hash: hash_bytes(&content),
        };
        cache.store_file_facts(&previous_key, &FileFacts::default())?;
        assert!(cache.entry_path(&previous_key).exists());

        let current_key = RepoFileFactCacheKey::new(file, &content);
        assert_ne!(previous_key.schema_version, current_key.schema_version);
        match cache.load_file_facts(&current_key) {
            CacheLoad::Miss => {}
            other => {
                return Err(format!(
                    "expected Miss across the pre-masking file-fact generation, got {other:?}"
                ));
            }
        }
        match cache.load_file_facts(&previous_key) {
            CacheLoad::Hit(_) => {}
            other => {
                return Err(format!(
                    "seed sanity: previous key should still read its own envelope, got {other:?}"
                ));
            }
        }
        super::ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn cold_current_run_then_warm_rerun_preserves_3286_semantics() -> Result<(), String> {
        // #3287: cold populate under the current generation from the real
        // indexer, warm-load the same identity, and prove the #3273/#3286
        // semantics survive as a genuine cache hit.
        let dir = isolated_dir("gen-cold-warm");
        super::ignore_remove_dir_all(&dir);
        let cache = RepoFileFactCache::at_dir(dir.clone());
        let file = Path::new("src/labels.rs");
        let source = cfg_test_helper_source();
        let content = source.as_bytes().to_vec();
        let key = RepoFileFactCacheKey::new(file, &content);

        // Cold: current producer facts carry the corrected semantics.
        let parsed = crate::analysis::syntax::RaRustSyntaxAdapter
            .summarize_file(file, source)
            .map_err(|error| format!("parse fixture: {error}"))?;
        cache.store_file_facts(&key, &parsed)?;
        let warm = match cache.load_file_facts(&key) {
            CacheLoad::Hit(facts) => facts,
            other => return Err(format!("expected warm Hit, got {other:?}")),
        };
        let helper = warm
            .functions
            .iter()
            .find(|function| function.name == "exercise_device_labels")
            .ok_or("helper missing from warm facts")?;
        assert!(
            helper.source_role.is_evidence_role(),
            "warm hit keeps the #3273 evidence role"
        );
        assert!(
            !warm
                .tests
                .iter()
                .any(|test| test.name == "exercise_device_labels"),
            "warm hit keeps TestFact reserved for actual tests"
        );
        assert!(
            warm.tests
                .iter()
                .any(|test| test.name == "helper_reaches_device_labels"),
            "warm hit keeps the real test as an executable selector"
        );
        super::ignore_remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn generation_law_follows_env_relocation_and_sharded_paths() -> Result<(), String> {
        // #3287: RIPR_CACHE_DIR relocation and sharded classified paths
        // obey the same generation law.
        let relocated = cache_base_dir_from_env(Path::new("/ws"), Ok("/custom/cache".to_string()));
        assert_eq!(relocated, PathBuf::from("/custom/cache"));

        let full = RepoSeamFactCache::at(Path::new("/ws"));
        assert!(
            full.dir.ends_with(CACHE_SCHEMA_VERSION),
            "full cache directory must be generation-scoped: {:?}",
            full.dir
        );
        assert!(
            full.sharded_dir
                .ends_with(SHARDED_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION),
            "sharded paths must be generation-scoped: {:?}",
            full.sharded_dir
        );
        let mut outer = full.sharded_dir.ancestors();
        // `ancestors()` yields the path itself first. Use that step so the
        // `#[must_use]` `Option` is not discarded with `let _ =`.
        let skipped_self = outer.next();
        assert!(
            skipped_self.is_some(),
            "ancestors() yields the sharded dir itself before its parents"
        );
        assert!(
            outer
                .next()
                .is_some_and(|component| component.ends_with(CACHE_SCHEMA_VERSION)),
            "sharded paths embed the outer generation and cannot bypass it: {:?}",
            full.sharded_dir
        );

        let compact = RepoSeamFactCache::at_compact_classified(Path::new("/ws"));
        assert!(
            compact
                .dir
                .ends_with(COMPACT_CLASSIFIED_SEAM_CACHE_SCHEMA_VERSION),
            "compact cache directory must be generation-scoped: {:?}",
            compact.dir
        );

        let file_facts = RepoFileFactCache::at(Path::new("/ws"));
        assert!(
            file_facts.dir.ends_with(FILE_FACT_CACHE_SCHEMA_VERSION),
            "file-fact cache directory must be generation-scoped: {:?}",
            file_facts.dir
        );
        Ok(())
    }

    #[test]
    fn production_entry_dirs_match_every_production_cache_constructor() {
        let root = Path::new("/ws");
        let full = RepoSeamFactCache::at(root);
        let compact = RepoSeamFactCache::at_compact_classified(root);
        // Independent expectation, hand-written here: only the two
        // sharded caches create subdirectories (a per-key directory and
        // a generation directory under `sharded_dir`); the single-entry,
        // corpus-fingerprint and file-fact caches write files directly
        // in their entry directory. Production derives its flags from
        // each constructor's `entry_dirs`/`entry_dir` (#6707), so this
        // table must not: flipping a constructor flag changes the
        // production side only and fails this test.
        let mut expected = vec![
            (full.dir.clone(), false),
            (full.sharded_dir.clone(), true),
            (compact.dir.clone(), false),
            (compact.sharded_dir.clone(), true),
            (RepoCorpusFingerprintCache::at(root).dir, false),
            (RepoFileFactCache::at(root).dir, false),
        ];
        #[cfg(feature = "lang-typescript")]
        expected.push((
            TypeScriptFileFactStore::at(root).dir_path().to_path_buf(),
            false,
        ));
        #[cfg(feature = "lang-python")]
        expected.push((
            PythonFileFactStore::at(root).dir_path().to_path_buf(),
            false,
        ));
        expected.extend([
            (RepoModuleTreeScanCache::at(root).dir, false),
            (RepoScopedInventoryCache::at(root).dir, false),
        ]);
        assert_eq!(production_entry_dirs(&cache_base_dir(root)), expected);
        // The constructors doctor's list is derived from must carry the
        // same flags, so a flag flipped in `entry_dirs`/`entry_dir`
        // alone (without touching `production_entry_dirs`) also fails.
        let mut constructed = Vec::new();
        constructed.extend(full.entry_dirs());
        constructed.extend(compact.entry_dirs());
        constructed.push(RepoCorpusFingerprintCache::at(root).entry_dir());
        constructed.push(RepoFileFactCache::at(root).entry_dir());
        #[cfg(feature = "lang-typescript")]
        constructed.push(TypeScriptFileFactStore::at(root).entry_dir());
        #[cfg(feature = "lang-python")]
        constructed.push(PythonFileFactStore::at(root).entry_dir());
        constructed.push(RepoModuleTreeScanCache::at(root).entry_dir());
        constructed.push(RepoScopedInventoryCache::at(root).entry_dir());
        assert_eq!(constructed, expected);
    }

    /// Analyzer identities another build of this same package version could
    /// have written: the bare version (every build before the cache keyed on
    /// the build) and a clean build of a different commit.
    fn other_builds_of_this_version() -> [String; 2] {
        [
            env!("CARGO_PKG_VERSION").to_string(),
            format!(
                "{}+0123456789abcdef0123456789abcdef01234567",
                env!("CARGO_PKG_VERSION")
            ),
        ]
    }

    #[test]
    fn file_facts_written_by_another_build_of_this_version_are_a_miss() -> Result<(), String> {
        let file = Path::new("src/lib.rs");
        let content = b"pub fn f() -> u32 { 1 }\n".to_vec();
        let current_key = RepoFileFactCacheKey::new(file, &content);
        for analyzer_version in other_builds_of_this_version() {
            let dir = isolated_dir("other-build-facts");
            super::ignore_remove_dir_all(&dir);
            let cache = RepoFileFactCache::at_dir(dir.clone());
            let other_build_key = RepoFileFactCacheKey {
                analyzer_version: analyzer_version.clone(),
                ..current_key.clone()
            };
            assert_ne!(other_build_key, current_key);
            let facts = FileFacts {
                path: file.to_path_buf(),
                ..FileFacts::default()
            };
            cache.store_file_facts(&other_build_key, &facts)?;
            match cache.load_file_facts(&other_build_key) {
                CacheLoad::Hit(_) => {}
                other => {
                    return Err(format!(
                        "seed sanity: {analyzer_version} should read its own entry, got {other:?}"
                    ));
                }
            }
            match cache.load_file_facts(&current_key) {
                CacheLoad::Miss => {}
                other => {
                    return Err(format!(
                        "file facts from build {analyzer_version} were served to build {}: {other:?}",
                        crate::build_identity::cache_identity()
                    ));
                }
            }
            // That miss is a build change, not a content change: another
            // build's entry must not mark the file as previously cached.
            assert!(
                !cache.known_file_paths().contains(file),
                "an entry from build {analyzer_version} was attributed as this file's earlier content"
            );
            cache.store_file_facts(&current_key, &facts)?;
            assert!(cache.known_file_paths().contains(file));
            super::ignore_remove_dir_all(&dir);
        }
        Ok(())
    }

    #[test]
    fn classified_seams_written_by_another_build_of_this_version_are_a_miss() -> Result<(), String>
    {
        let current_key = WorkspaceKeyContext {
            workspace_root: Path::new("/ws"),
            cfg_features: None,
            config_text: None,
            test_intent_text: None,
            suppressions_text: None,
        }
        .cache_key(hash_str("corpus"));
        for analyzer_version in other_builds_of_this_version() {
            let dir = isolated_dir("other-build-seams");
            super::ignore_remove_dir_all(&dir);
            let cache = RepoSeamFactCache::at_dir(dir.clone());
            let other_build_key = RepoSeamCacheKey {
                analyzer_version: analyzer_version.clone(),
                ..current_key.clone()
            };
            cache.store_classified_seams_with_limit(
                &other_build_key,
                &[],
                None,
                CLASSIFIED_SEAM_CACHE_STORE_LIMIT,
            )?;
            match cache.load_classified_seams_with_fallback(&other_build_key) {
                CacheLoad::Hit(_) => {}
                other => {
                    return Err(format!(
                        "seed sanity: {analyzer_version} should read its own entry, got {other:?}"
                    ));
                }
            }
            match cache.load_classified_seams_with_fallback(&current_key) {
                CacheLoad::Miss => {}
                other => {
                    return Err(format!(
                        "classified seams from build {analyzer_version} were served to build {}: {other:?}",
                        crate::build_identity::cache_identity()
                    ));
                }
            }
            super::ignore_remove_dir_all(&dir);
        }
        Ok(())
    }

    fn content_hash_for(content: &[u8]) -> String {
        use std::fmt::Write as _;
        let digest = <sha2::Sha256 as sha2::Digest>::digest(content);
        let mut hex = String::with_capacity(digest.len() * 2);
        for byte in digest {
            let wrote = write!(hex, "{byte:02x}");
            assert!(wrote.is_ok(), "writing hex into a String is infallible");
        }
        hex
    }
}

/// #7047: after a successful file-fact store, prune sibling schema directories
/// that this build can never serve. Kept at the end of the file so the tests
/// stay away from open-PR hunks around the generation-pin table.
#[cfg(test)]
mod file_fact_stale_schema_prune_tests {
    use super::*;

    fn scratch(label: &str) -> Result<PathBuf, String> {
        std::fs::create_dir_all(std::env::temp_dir()).map_err(|error| error.to_string())?;
        let dir = super::tests::isolated_dir(label);
        super::ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|error| format!("create scratch: {error}"))?;
        Ok(dir)
    }

    fn store_one(cache: &RepoFileFactCache) -> Result<(), String> {
        let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"pub fn cached() {}\n");
        cache
            .store_file_facts(&key, &FileFacts::default())
            .map_err(|error| error.message)
    }

    fn plant_dir(path: &Path, marker: &str) -> Result<(), String> {
        std::fs::create_dir_all(path)
            .map_err(|error| format!("plant dir {}: {error}", path.display()))?;
        std::fs::write(path.join(marker), b"stale")
            .map_err(|error| format!("plant marker {}: {error}", path.display()))
    }

    #[test]
    fn successful_store_removes_stale_schema_sibling_and_keeps_current() -> Result<(), String> {
        let base = scratch("prune-stale-schema")?;
        let cache = RepoFileFactCache::at_base(&base);
        let layer = base.join(CacheLayer::FileFacts.name());
        plant_dir(&layer.join("1.31"), "old.json")?;
        store_one(&cache)?;

        let current = layer.join(FILE_FACT_CACHE_SCHEMA_VERSION);
        if !current.is_dir() {
            return Err(format!("current schema dir missing: {}", current.display()));
        }
        let stale = layer.join("1.31");
        if stale.exists() {
            super::ignore_remove_dir_all(&base);
            return Err("stale 1.31 sibling must be removed after a successful store".to_string());
        }
        super::ignore_remove_dir_all(&base);
        Ok(())
    }

    #[test]
    fn successful_store_keeps_non_version_sibling_dir_and_file() -> Result<(), String> {
        let base = scratch("prune-keep-non-version")?;
        let cache = RepoFileFactCache::at_base(&base);
        let layer = base.join(CacheLayer::FileFacts.name());
        plant_dir(&layer.join("notes"), "readme.txt")?;
        std::fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
        std::fs::write(layer.join("stray.json"), b"{}").map_err(|error| error.to_string())?;
        store_one(&cache)?;

        if !layer.join("notes").join("readme.txt").is_file() {
            super::ignore_remove_dir_all(&base);
            return Err("non-version sibling directory must be kept".to_string());
        }
        if !layer.join("stray.json").is_file() {
            super::ignore_remove_dir_all(&base);
            return Err("non-version sibling file must be kept".to_string());
        }
        super::ignore_remove_dir_all(&base);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn successful_store_does_not_follow_or_remove_through_symlinked_version_sibling()
    -> Result<(), String> {
        let base = scratch("prune-symlink-version")?;
        let cache = RepoFileFactCache::at_base(&base);
        let layer = base.join(CacheLayer::FileFacts.name());
        std::fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
        let target = base.join("outside-target");
        plant_dir(&target, "keep-me")?;
        std::os::unix::fs::symlink(&target, layer.join("1.31"))
            .map_err(|error| error.to_string())?;
        store_one(&cache)?;

        let link_meta = std::fs::symlink_metadata(layer.join("1.31"))
            .map_err(|error| format!("symlink metadata: {error}"))?;
        if !link_meta.file_type().is_symlink() {
            super::ignore_remove_dir_all(&base);
            return Err("version-named symlink sibling must remain a symlink".to_string());
        }
        if !target.join("keep-me").is_file() {
            super::ignore_remove_dir_all(&base);
            return Err("symlink target must not be removed through".to_string());
        }
        super::ignore_remove_dir_all(&base);
        Ok(())
    }

    #[test]
    fn failed_store_does_not_prune_stale_schema_sibling() -> Result<(), String> {
        let base = scratch("prune-failed-store")?;
        let cache = RepoFileFactCache::at_base(&base);
        let layer = base.join(CacheLayer::FileFacts.name());
        plant_dir(&layer.join("1.31"), "old.json")?;
        std::fs::write(
            layer.join(FILE_FACT_CACHE_SCHEMA_VERSION),
            b"not a directory",
        )
        .map_err(|error| error.to_string())?;
        match store_one(&cache) {
            Err(_) => {}
            Ok(()) => {
                super::ignore_remove_dir_all(&base);
                return Err("store through a file component must fail".to_string());
            }
        }
        if !layer.join("1.31").join("old.json").is_file() {
            super::ignore_remove_dir_all(&base);
            return Err("failed store must not prune the stale sibling".to_string());
        }
        super::ignore_remove_dir_all(&base);
        Ok(())
    }

    #[test]
    fn successful_store_does_not_touch_paths_outside_the_cache_base() -> Result<(), String> {
        let parent = scratch("prune-outside-parent")?;
        let base = parent.join("cache-base");
        std::fs::create_dir_all(&base).map_err(|error| error.to_string())?;
        let cache = RepoFileFactCache::at_base(&base);
        plant_dir(&parent.join("1.31"), "outside.json")?;
        plant_dir(
            &base.join("unrelated").join("1.31"),
            "inside-unrelated.json",
        )?;
        store_one(&cache)?;

        if !parent.join("1.31").join("outside.json").is_file() {
            super::ignore_remove_dir_all(&parent);
            return Err("directory outside the cache base must be left untouched".to_string());
        }
        if !base
            .join("unrelated")
            .join("1.31")
            .join("inside-unrelated.json")
            .is_file()
        {
            super::ignore_remove_dir_all(&parent);
            return Err(
                "same-named directory outside repo-file-facts must be left untouched".to_string(),
            );
        }
        super::ignore_remove_dir_all(&parent);
        Ok(())
    }

    #[test]
    fn successful_store_does_not_prune_tracked_stale_schema_sibling() -> Result<(), String> {
        // Production `CorruptIgnored` still parses and stores (#7780). Prune
        // must not delete a Git-tracked schema sibling in that untrusted base.
        let root = scratch("prune-tracked-schema")?;
        crate::git::run_git(&root, &["init", "-q"])
            .map_err(|error| format!("git init: {error}"))?;
        let cache = RepoFileFactCache::at_base(&root);
        let layer = root.join(CacheLayer::FileFacts.name());
        plant_dir(&layer.join("1.31"), "old.json")?;
        crate::git::run_git(&root, &["add", "-f", "--", "."])
            .map_err(|error| format!("git add: {error}"))?;
        match cache.load_file_facts(&RepoFileFactCacheKey::new(
            Path::new("src/lib.rs"),
            b"pub fn cached() {}\n",
        )) {
            CacheLoad::CorruptIgnored { reason } if reason.contains("tracked by Git") => {}
            other => {
                super::ignore_remove_dir_all(&root);
                return Err(format!(
                    "tracked cache base must be refused on load, got {other:?}"
                ));
            }
        }
        store_one(&cache)?;
        if !layer.join("1.31").join("old.json").is_file() {
            super::ignore_remove_dir_all(&root);
            return Err(
                "tracked stale 1.31 sibling must remain after a successful store".to_string(),
            );
        }
        super::ignore_remove_dir_all(&root);
        Ok(())
    }
}

/// #7047: after a successful file-fact store, entries written by older builds
/// in the current schema directory are removed, keeping the current build and
/// the most recently written other builds.
#[cfg(test)]
mod file_fact_stale_build_prune_tests {
    use super::build_retention::{BUILD_USE_DIR as FILE_FACT_BUILD_USE_DIR, build_use_marker_name};
    use super::*;

    fn scratch(label: &str) -> Result<PathBuf, String> {
        std::fs::create_dir_all(std::env::temp_dir()).map_err(|error| error.to_string())?;
        let dir = super::tests::isolated_dir(label);
        super::ignore_remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|error| format!("create scratch: {error}"))?;
        Ok(dir)
    }

    /// Bytes of a real current-build entry, from a throwaway cache.
    fn current_entry_bytes(label: &str) -> Result<Vec<u8>, String> {
        let base = scratch(label)?;
        let cache = RepoFileFactCache::at_dir(base.clone());
        let key = RepoFileFactCacheKey::new(Path::new("src/template.rs"), b"pub fn t() {}\n");
        cache
            .store_file_facts(&key, &FileFacts::default())
            .map_err(|error| error.message)?;
        let bytes = std::fs::read(base.join(key.filename()))
            .map_err(|error| format!("read template entry: {error}"));
        super::ignore_remove_dir_all(&base);
        bytes
    }

    /// Plants an entry whose header names `analyzer` and whose mtime is
    /// `age_days` days in the past.
    fn plant_build_entry(
        dir: &Path,
        template: &[u8],
        name: &str,
        analyzer: &str,
        age_days: u64,
    ) -> Result<PathBuf, String> {
        let text = String::from_utf8(template.to_vec()).map_err(|error| error.to_string())?;
        let identity = crate::build_identity::cache_identity();
        let needle = format!("\"analyzer_version\":\"{identity}\"");
        let pretty_needle = format!("\"analyzer_version\": \"{identity}\"");
        let replaced = if text.contains(&needle) {
            text.replacen(&needle, &format!("\"analyzer_version\":\"{analyzer}\""), 1)
        } else if text.contains(&pretty_needle) {
            text.replacen(
                &pretty_needle,
                &format!("\"analyzer_version\": \"{analyzer}\""),
                1,
            )
        } else {
            return Err("template entry has no analyzer_version field".to_string());
        };
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let path = dir.join(name);
        std::fs::write(&path, replaced).map_err(|error| format!("plant {name}: {error}"))?;
        let when =
            std::time::SystemTime::now() - std::time::Duration::from_secs(age_days * 24 * 60 * 60);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(when))
            .map_err(|error| format!("set mtime {name}: {error}"))?;
        let header = read_file_fact_header(&path).ok_or("planted header unreadable")?;
        if header.analyzer_version != analyzer {
            return Err(format!("planted header names {}", header.analyzer_version));
        }
        Ok(path)
    }

    fn store_one(cache: &RepoFileFactCache) -> Result<PathBuf, String> {
        let key = RepoFileFactCacheKey::new(Path::new("src/lib.rs"), b"pub fn cached() {}\n");
        cache
            .store_file_facts(&key, &FileFacts::default())
            .map_err(|error| error.message)?;
        Ok(cache.entry_path(&key))
    }

    #[test]
    fn store_keeps_current_and_two_newest_other_builds_and_removes_older() -> Result<(), String> {
        let template = current_entry_bytes("build-prune-template")?;
        let base = scratch("build-prune-retention")?;
        let cache = RepoFileFactCache::at_base(&base);
        let dir = base
            .join(CacheLayer::FileFacts.name())
            .join(FILE_FACT_CACHE_SCHEMA_VERSION);
        let oldest_a = plant_build_entry(&dir, &template, "a1.json", "0.9.0+old", 40)?;
        let oldest_b = plant_build_entry(&dir, &template, "a2.json", "0.9.0+old", 39)?;
        let middle = plant_build_entry(&dir, &template, "b.json", "0.10.0+mid", 20)?;
        let newest = plant_build_entry(&dir, &template, "c.json", "0.10.1+new", 10)?;
        let current = store_one(&cache)?;

        let state = |path: &Path| path.exists();
        let observed = (
            state(&oldest_a),
            state(&oldest_b),
            state(&middle),
            state(&newest),
            state(&current),
        );
        super::ignore_remove_dir_all(&base);
        if observed != (false, false, true, true, true) {
            return Err(format!(
                "expected (oldest gone x2, middle, newest, current kept), got {observed:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn store_leaves_unreadable_temp_and_non_json_files() -> Result<(), String> {
        let template = current_entry_bytes("build-prune-template-2")?;
        let base = scratch("build-prune-unreadable")?;
        let cache = RepoFileFactCache::at_base(&base);
        let dir = base
            .join(CacheLayer::FileFacts.name())
            .join(FILE_FACT_CACHE_SCHEMA_VERSION);
        for (index, age) in [40_u64, 30, 20].iter().enumerate() {
            plant_build_entry(
                &dir,
                &template,
                &format!("old{index}.json"),
                &format!("0.8.{index}+x"),
                *age,
            )?;
        }
        let garbage = dir.join("garbage.json");
        std::fs::write(&garbage, b"not json").map_err(|error| error.to_string())?;
        let temp = dir.join(".ripr-atomic-1-2-3.tmp");
        std::fs::write(&temp, b"partial").map_err(|error| error.to_string())?;
        let note = dir.join("README");
        std::fs::write(&note, b"keep").map_err(|error| error.to_string())?;
        store_one(&cache)?;

        let observed = (
            dir.join("old0.json").exists(),
            garbage.exists(),
            temp.exists(),
            note.exists(),
        );
        super::ignore_remove_dir_all(&base);
        if observed != (false, true, true, true) {
            return Err(format!(
                "expected (oldest build gone, garbage/temp/note kept), got {observed:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn at_dir_test_roots_never_prune_other_builds() -> Result<(), String> {
        let template = current_entry_bytes("build-prune-template-3")?;
        let dir = scratch("build-prune-at-dir")?;
        let cache = RepoFileFactCache::at_dir(dir.clone());
        let mut planted = Vec::new();
        for (index, age) in [40_u64, 30, 20].iter().enumerate() {
            planted.push(plant_build_entry(
                &dir,
                &template,
                &format!("old{index}.json"),
                &format!("0.7.{index}+x"),
                *age,
            )?);
        }
        store_one(&cache)?;
        let all_kept = planted.iter().all(|path| path.exists());
        super::ignore_remove_dir_all(&dir);
        if !all_kept {
            return Err("a non-production cache root must not prune".to_string());
        }
        Ok(())
    }

    fn plant_use_marker(layer: &Path, build: &str, age_days: u64) -> Result<(), String> {
        let dir = layer.join(FILE_FACT_BUILD_USE_DIR);
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        let path = dir.join(build_use_marker_name(build));
        std::fs::write(&path, build).map_err(|error| error.to_string())?;
        let when =
            std::time::SystemTime::now() - std::time::Duration::from_secs(age_days * 24 * 60 * 60);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(when))
            .map_err(|error| format!("set marker mtime: {error}"))
    }

    #[test]
    fn hit_only_build_with_a_fresh_use_marker_is_kept_over_newer_writers() -> Result<(), String> {
        let template = current_entry_bytes("build-prune-template-4")?;
        let base = scratch("build-prune-use-marker")?;
        let cache = RepoFileFactCache::at_base(&base);
        let layer = base.join(CacheLayer::FileFacts.name());
        let dir = layer.join(FILE_FACT_CACHE_SCHEMA_VERSION);
        // The editor build wrote its entries long ago but still serves hits.
        let editor = plant_build_entry(&dir, &template, "editor.json", "0.11.0+editor", 60)?;
        plant_use_marker(&layer, "0.11.0+editor", 0)?;
        let dev_old = plant_build_entry(&dir, &template, "dev1.json", "0.11.0+dev1", 30)?;
        let dev_mid = plant_build_entry(&dir, &template, "dev2.json", "0.11.0+dev2", 20)?;
        let dev_new = plant_build_entry(&dir, &template, "dev3.json", "0.11.0+dev3", 10)?;
        store_one(&cache)?;
        let observed = (
            editor.exists(),
            dev_old.exists(),
            dev_mid.exists(),
            dev_new.exists(),
        );
        super::ignore_remove_dir_all(&base);
        if observed != (true, false, false, true) {
            return Err(format!(
                "expected (editor kept, dev1 gone, dev2 gone, dev3 kept), got {observed:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn grace_needs_a_hit_marker_and_write_only_builds_get_none() -> Result<(), String> {
        let template = current_entry_bytes("build-prune-template-5")?;
        let base = scratch("build-prune-grace")?;
        let cache = RepoFileFactCache::at_base(&base);
        let layer = base.join(CacheLayer::FileFacts.name());
        let dir = layer.join(FILE_FACT_CACHE_SCHEMA_VERSION);
        // Four write-only dirty rebuilds from the last few days, plus one
        // build that only hits, last seen 5 days ago (inside the grace).
        let hitter = plant_build_entry(&dir, &template, "hitter.json", "0.6.9+hits", 50)?;
        plant_use_marker(&layer, "0.6.9+hits", 5)?;
        let mut writers = Vec::new();
        for (index, age) in [4_u64, 3, 2, 1].iter().enumerate() {
            writers.push(plant_build_entry(
                &dir,
                &template,
                &format!("dirty{index}.json"),
                &format!("0.6.{index}+dirty"),
                *age,
            )?);
        }
        // A spoofed marker (name is not the hash of its content) is ignored.
        let spoof_dir = layer.join(FILE_FACT_BUILD_USE_DIR);
        std::fs::write(spoof_dir.join("0000000000000000"), "0.6.0+dirty")
            .map_err(|error| error.to_string())?;
        store_one(&cache)?;
        let observed = (
            hitter.exists(),
            writers.iter().map(|path| path.exists()).collect::<Vec<_>>(),
        );
        super::ignore_remove_dir_all(&base);
        if observed != (true, vec![false, false, true, true]) {
            return Err(format!(
                "expected hitter kept, two oldest dirty builds gone, two newest kept; got {observed:?}"
            ));
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn use_marker_is_never_written_through_a_symlinked_marker_dir() -> Result<(), String> {
        let base = scratch("build-prune-marker-symlink")?;
        let outside = scratch("build-prune-marker-outside")?;
        let layer = base.join(CacheLayer::FileFacts.name());
        std::fs::create_dir_all(&layer).map_err(|error| error.to_string())?;
        std::os::unix::fs::symlink(&outside, layer.join(FILE_FACT_BUILD_USE_DIR))
            .map_err(|error| format!("symlink: {error}"))?;
        let cache = RepoFileFactCache::at_base(&base);
        let key = RepoFileFactCacheKey::new(Path::new("src/sym.rs"), b"pub fn s() {}\n");
        cache
            .store_file_facts(&key, &FileFacts::default())
            .map_err(|error| error.message)?;
        let hit = matches!(cache.load_file_facts(&key), CacheLoad::Hit(_));
        cache.note_build_use();
        let outside_written = std::fs::read_dir(&outside)
            .map(|entries| entries.count())
            .unwrap_or(0);
        super::ignore_remove_dir_all(&base);
        super::ignore_remove_dir_all(&outside);
        if !hit || outside_written != 0 {
            return Err(format!("hit={hit} files written outside={outside_written}"));
        }
        Ok(())
    }

    #[test]
    fn noting_a_hit_records_the_use_marker_and_a_plain_read_does_not() -> Result<(), String> {
        let base = scratch("build-prune-hit-marker")?;
        let cache = RepoFileFactCache::at_base(&base);
        let key = RepoFileFactCacheKey::new(Path::new("src/hit.rs"), b"pub fn hit() {}\n");
        cache
            .store_file_facts(&key, &FileFacts::default())
            .map_err(|error| error.message)?;
        let identity = crate::build_identity::cache_identity();
        let marker = base
            .join(CacheLayer::FileFacts.name())
            .join(FILE_FACT_BUILD_USE_DIR)
            .join(build_use_marker_name(identity));
        let before_hit = marker.exists();
        let plain_read_wrote = {
            let _ = cache.load_file_facts(&key);
            marker.exists()
        };
        let hit = matches!(cache.load_file_facts(&key), CacheLoad::Hit(_));
        cache.note_build_use();
        let content = std::fs::read_to_string(&marker).unwrap_or_default();
        super::ignore_remove_dir_all(&base);
        if before_hit || plain_read_wrote || !hit || content != identity {
            return Err(format!(
                "before_hit={before_hit} plain_read_wrote={plain_read_wrote} hit={hit} marker_content_matches={}",
                content == identity
            ));
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn prune_never_deletes_through_a_symlinked_layer_dir() -> Result<(), String> {
        let template = current_entry_bytes("build-prune-template-6")?;
        let base = scratch("build-prune-layer-symlink")?;
        let outside = scratch("build-prune-layer-outside")?;
        let outside_schema = outside.join(FILE_FACT_CACHE_SCHEMA_VERSION);
        let mut planted = Vec::new();
        for (index, age) in [40_u64, 30, 20].iter().enumerate() {
            planted.push(plant_build_entry(
                &outside_schema,
                &template,
                &format!("victim{index}.json"),
                &format!("0.5.{index}+x"),
                *age,
            )?);
        }
        std::os::unix::fs::symlink(&outside, base.join(CacheLayer::FileFacts.name()))
            .map_err(|error| format!("symlink: {error}"))?;
        let cache = RepoFileFactCache::at_base(&base);
        let _ = store_one(&cache);
        let all_kept = planted.iter().all(|path| path.exists());
        super::ignore_remove_dir_all(&base);
        super::ignore_remove_dir_all(&outside);
        if !all_kept {
            return Err("prune deleted files through a symlinked layer dir".to_string());
        }
        Ok(())
    }
}
