//! Generation-owned facts with independent ordered flat and file membership.
//!
//! Parser/cache `FileFacts` remains the owned wire DTO. Its facts are moved into
//! these arenas once; membership is never inferred from a name, span or path.
use super::model::*;
use crate::analysis::syntax::{MacroBindingCandidates, ModuleItemScopes};
use serde::ser::{SerializeMap, SerializeStruct};
use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut, Index, IndexMut};
use std::path::{Path, PathBuf};

/// Offsets cannot be constructed outside this module or exchanged between
/// function/test arenas. They are never serialized or exposed by a reader.
#[derive(Debug)]
pub(super) struct FactId<T> {
    offset: usize,
    kind: PhantomData<fn() -> T>,
}
impl<T> PartialEq for FactId<T> {
    fn eq(&self, other: &Self) -> bool {
        self.offset == other.offset
    }
}
impl<T> Eq for FactId<T> {}
impl<T> PartialOrd for FactId<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl<T> Ord for FactId<T> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.offset.cmp(&other.offset)
    }
}
impl<T> Copy for FactId<T> {}
impl<T> Clone for FactId<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> FactId<T> {
    fn new(offset: usize) -> Self {
        Self {
            offset,
            kind: PhantomData,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct FactArena<T> {
    records: Vec<T>,
}
impl<T> Default for FactArena<T> {
    fn default() -> Self {
        Self {
            records: Vec::new(),
        }
    }
}
impl<T> FactArena<T> {
    pub(super) fn allocate(&mut self, fact: T) -> FactId<T> {
        let id = FactId::new(self.records.len());
        self.records.push(fact);
        id
    }
}
impl<T> Deref for FactArena<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.records
    }
}
impl<T> DerefMut for FactArena<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.records
    }
}
impl<T> Index<FactId<T>> for FactArena<T> {
    type Output = T;
    fn index(&self, id: FactId<T>) -> &T {
        &self.records[id.offset]
    }
}
impl<T> IndexMut<FactId<T>> for FactArena<T> {
    fn index_mut(&mut self, id: FactId<T>) -> &mut T {
        &mut self.records[id.offset]
    }
}

fn validate<'a, T: 'a>(
    arena: &[T],
    ids: impl Iterator<Item = &'a FactId<T>>,
    kind: &str,
) -> Result<(), String> {
    for (position, id) in ids.enumerate() {
        if position.is_multiple_of(1024) {
            crate::analysis::cancellation::checkpoint()?;
        }
        if id.offset >= arena.len() {
            return Err(format!(
                "invalid {kind} fact membership: {} >= {}; report this as a ripr bug with the command and workspace shape",
                id.offset,
                arena.len()
            ));
        }
    }
    Ok(())
}

/// Test-only tally of `compute_verified_polling_helpers` runs for one index.
#[cfg(test)]
#[derive(Default)]
struct PollingHelperDiscoveryScanCounter(std::sync::atomic::AtomicUsize);

#[cfg(test)]
impl Clone for PollingHelperDiscoveryScanCounter {
    fn clone(&self) -> Self {
        Self(std::sync::atomic::AtomicUsize::new(
            self.0.load(std::sync::atomic::Ordering::Relaxed),
        ))
    }
}

#[cfg(test)]
impl std::fmt::Debug for PollingHelperDiscoveryScanCounter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PollingHelperDiscoveryScanCounter")
            .field(&self.0.load(std::sync::atomic::Ordering::Relaxed))
            .finish()
    }
}

#[cfg(test)]
impl PollingHelperDiscoveryScanCounter {
    fn increment(&self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    fn take(&self) -> usize {
        self.0.swap(0, std::sync::atomic::Ordering::Relaxed)
    }
}

#[derive(Clone, Debug, Default)]
pub struct RustIndex {
    pub(super) files: BTreeMap<PathBuf, IndexedFileFacts>,
    pub(super) function_order: Vec<FactId<FunctionFact>>,
    pub(super) test_order: Vec<FactId<TestFact>>,
    pub(super) function_facts: FactArena<FunctionFact>,
    pub(super) test_facts: FactArena<TestFact>,
    function_positions: Vec<usize>,
    test_positions: Vec<usize>,
    membership_revision: u64,
    pub package_names: BTreeSet<String>,
    /// The identifier the root package's library is imported as (#8999);
    /// `None` when not established. Not serialized, like `macro_owned_crates`.
    pub(crate) root_library_name: Option<String>,
    /// What a package-narrowed index leaves out (#21287); `None` when it
    /// leaves out nothing or the caller did not say. Not serialized.
    pub(crate) package_scope: Option<std::sync::Arc<super::PackageScope>>,
    /// `package_names` plus the crate names of workspace members that have
    /// at least one indexed file. Only the trusted-macro binding scan reads
    /// it: a glob import from such a crate brings in macros whose
    /// definitions the scan already reads. The same-name import gate keeps
    /// `package_names`, because a sibling crate's function can still take a
    /// bare call meant for the owner.
    pub(crate) macro_owned_crates: BTreeSet<String>,
    /// `package_names` plus the crate names of every workspace member, indexed
    /// or not (#10061). Not serialized, like `macro_owned_crates`.
    pub(crate) workspace_crates: BTreeSet<String>,
    /// Crate roots the owning manifests name with `path = ...` (#10298),
    /// workspace-relative. Not serialized, like `macro_owned_crates`.
    pub(crate) declared_crate_roots: BTreeSet<PathBuf>,
    /// The directories of the workspace members (as read from the root
    /// manifest), so a trait declared in a member the index does not hold can
    /// be resolved on demand (#10061). Not serialized.
    pub(crate) workspace_member_dirs: Vec<std::path::PathBuf>,
    /// Whether a drop-in assertion crate (`pretty_assertions`) imported by a
    /// file is the registry package. Unset for an index assembled without a
    /// manifest walk, which verifies nothing.
    pub(crate) drop_in_manifests: super::drop_in::DropInManifests,
    /// The crate names under which a test's crate imports a workspace
    /// member's library, read from member manifests. Unset for an index
    /// assembled without a manifest walk, which names nothing.
    pub(crate) member_crates: super::member_crates::MemberCrates,
    /// All module parents approved by composition, independently of its
    /// canonical role explanation. Transient: rebuilt after file-cache reads.
    pub(crate) execution_module_parents: Option<BTreeMap<PathBuf, Vec<SourceRoleProvenanceEdge>>>,
    /// Files whose module context passes through an exact `#[cfg(kani)]`
    /// out-of-line module declaration (#13736): compiled only by the Kani
    /// verifier, so verification source rather than production. Set by the
    /// composition pass; transient like `execution_module_parents`, and
    /// cleared on any membership change so a stale verdict cannot linger.
    pub(crate) cfg_kani_module_files: BTreeSet<PathBuf>,
    /// #18314: some parsed out-of-line `mod name;` (default or literal
    /// `#[path]`) names a child file the index does not hold (an unindexed
    /// symlink or hidden-directory module, a missing file). Files that child
    /// mounts get no module edge and would look orphaned. Set by the
    /// composition pass; transient like `execution_module_parents`.
    pub(crate) unresolved_module_declaration: bool,
    /// Files whose tests composition withheld because every execution root
    /// is a target `cargo test` does not run (#14962: `[lib] test = false`
    /// and kin, from cargo metadata). Transient like
    /// `cfg_kani_module_files`; the same-run extension reads it to refuse a
    /// merge that revives those tests (#12947).
    pub(crate) cargo_test_skipped_files: BTreeSet<PathBuf>,
    /// Text of each literal `include!` fragment that is not an indexed Rust
    /// file (#20044), keyed by its workspace-relative path. The fragment is
    /// part of its includer's compilation unit, so name scans that read the
    /// indexed sources (unseen-reach) must read this text too. Transient:
    /// rebuilt by role composition, never serialized.
    ///
    /// It also holds each file that [`Self::external_docs_read`] stands for.
    pub(crate) unindexed_fragment_sources: BTreeMap<PathBuf, String>,
    /// `None` for an index that spans the workspace, which may decide from
    /// its own sources that nothing names a function. `Some(..)` for an
    /// index built from a few files (`FileSeamIndex`): its sources cannot
    /// rule out a caller in another file, so the value is what the caller's
    /// workspace-wide reading says about the one owner it asks about
    /// (#20755). Transient, never serialized.
    pub(crate) uncalled_owner_vouch: Option<bool>,
    /// The root the composition pass ran against, for readers that must
    /// look at files the index does not hold (#20863). `None` for an index
    /// assembled without that pass.
    pub(crate) workspace_root: Option<PathBuf>,
    /// The answers of [`Self::has_relative_imports`], each read from disk
    /// once. Cleared by the composition pass.
    pub(crate) relative_imports_memo: std::sync::Arc<std::sync::Mutex<BTreeMap<PathBuf, bool>>>,
    /// The text of the Rust files on disk that this index does not hold
    /// ([`super::skipped_sources::skipped_rust_sources`]), read on first
    /// use. `None` inside is doubt. Cleared on any membership change.
    pub(crate) skipped_rust_sources: std::sync::OnceLock<Option<std::sync::Arc<[String]>>>,
    pub include_parents: BTreeMap<PathBuf, ResolvedIncludeParent>,
    pub include_limitations: Vec<RustIncludeLimitation>,
    pub non_utf8_sources: BTreeSet<PathBuf>,
    pub(crate) include_targets: BTreeSet<PathBuf>,
    pub harness_subjects: Vec<HarnessSubjectFact>,
    pub harness_limitations: Vec<HarnessLimitationFact>,
    pub(crate) workspace_authority: Option<WorkspaceRootAuthority>,
    /// Per-analysis call-identity memos (#7716 residual): one workspace
    /// shape pass and one identity per owner definition. The index is
    /// rebuilt per analysis run and its sources never change after the
    /// build (the post-build oracle-policy pass edits only test assertion
    /// facts), so the memos can never answer for sources other than the
    /// ones they were computed from; a cloned index starts empty.
    pub(crate) call_identity_memos: crate::analysis::classify::CallIdentityMemos,
    /// Complete-source syntax and lexical answers, owned by immutable source
    /// snapshots rather than by individual owners or probe computations.
    pub(crate) source_syntax: crate::analysis::syntax::SourceSyntaxMemos,
    /// The committed `.snap` files under the workspace root, read on first
    /// use (#12189). Not serialized: a rebuilt or deserialized index reads
    /// the listing again.
    pub(crate) snapshot_listing: crate::analysis::rust_snapshot_files::SnapshotListingCell,
    /// `assert_*snapshot` macros any workspace file defines, read on first
    /// use (#12720). Not serialized, like the listing.
    pub(crate) local_snapshot_macros: crate::analysis::rust_snapshot_files::LocalSnapshotMacrosCell,
    /// Files whose external docs are all literal `include_str!` files whose
    /// text is in [`Self::unindexed_fragment_sources`] (#21271), so the
    /// unseen-reach scan reads that text instead of assuming that the docs
    /// call every function. Transient, like the map it describes.
    pub(crate) external_docs_read: BTreeSet<PathBuf>,
    /// Run-scoped blanket-impl proxy map, built once per index and reused by
    /// every withheld finding (#13041 review). A cloned index copies the
    /// populated map, and every method that changes the index's functions
    /// or files resets it alongside the call-identity memos, so a mutated
    /// index (or a mutated clone) rebuilds it from its own sources.
    pub(crate) blanket_proxy_call_names: std::sync::OnceLock<BTreeMap<String, Vec<String>>>,
    /// Verified poll-to-completion helper names for async-owner pins (#10633).
    /// Reset with `blanket_proxy_call_names` when function membership changes.
    pub(crate) verified_polling_helpers_memo: std::sync::OnceLock<BTreeSet<String>>,
    /// How often this index recomputed verified poll helpers (#10633 tests).
    #[cfg(test)]
    polling_helper_discovery_scans: PollingHelperDiscoveryScanCounter,
    /// The display name and synthetic source of each registered doc
    /// example test, keyed by (file, start line) (#6648). A doctest is its
    /// own crate: its scopes come from this text, not from the file that
    /// holds the comment.
    pub(super) doctest_sources: BTreeMap<(PathBuf, usize), (String, std::sync::Arc<str>)>,
    /// Per doctested library root, the cfg atoms of attributes that kept a
    /// fenced doc example from being registered (#14935). Rebuilt with the
    /// doctests on every registration pass.
    pub(super) refused_doctest_gate_atoms: BTreeMap<PathBuf, std::collections::BTreeSet<String>>,
    /// Named trybuild pass-selection limits (#6646). Rebuilt on every pass
    /// registration; never serialized.
    pub(crate) trybuild_pass_limitations: Vec<super::trybuild_pass::TrybuildPassLimitation>,
    /// Each pass file registered as trybuild test evidence, with the runner
    /// files that select it (#6979). Rebuilt on every pass registration.
    pub(crate) trybuild_pass_runners: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
    pub(super) proptest_receipts:
        BTreeMap<(PathBuf, usize, String), super::proptest::ProptestReceipt>,
    /// Analysis-local failed verification, never part of raw FileFacts or a
    /// serialized provider receipt. Rebuilt together with property registration.
    pub(super) proptest_metadata_failures:
        BTreeMap<(PathBuf, usize, String), super::proptest::ProptestMetadataFailure>,
    /// Transient VP3R resource edges; rebuilt during index construction (#5171).
    pub(crate) resource_dependencies: super::resource_dependencies::ResourceDependencyFacts,
    pub(super) bolero_receipts: BTreeMap<(PathBuf, usize, String), super::bolero::BoleroReceipt>,
    /// Tests whose same-file helper asserts after forwarding the test's
    /// closure to a call the helper-credit pass cannot show runs it (#9981),
    /// keyed by (file, start line, name). Transient: rebuilt by every run of
    /// that pass, never serialized.
    pub(super) forwarded_callback_limits:
        BTreeMap<(PathBuf, usize, String), super::test_helpers::ForwardedCallbackLimit>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct IndexedFileFacts {
    pub(super) data: FileData,
    pub(super) functions: Vec<FactId<FunctionFact>>,
    pub(super) tests: Vec<FactId<TestFact>>,
}

/// Non-fact metadata is owned by the containing file, independently of each
/// fact's own `file` identity. Those identities are intentionally not conflated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileData {
    pub path: PathBuf,
    pub returns: Vec<ReturnFact>,
    pub literals: Vec<LiteralFact>,
    pub probe_shapes: Vec<ProbeShapeFact>,
    pub used_lexical_fallback: bool,
    pub module_declarations: Vec<ModuleDeclarationFact>,
    pub unresolved_property_macros: Vec<UnresolvedPropertyMacroFact>,
    pub verus_guard_facts: Vec<crate::analysis::verus::VerusGuardFact>,
    pub role_provenance: SourceRoleProvenance,
    pub source: std::sync::Arc<str>,
    pub(crate) item_scopes: Option<Box<ModuleItemScopes>>,
    pub(crate) macro_candidates: Option<Box<MacroBindingCandidates>>,
    /// See [`FileFacts::external_docs`].
    pub(crate) external_docs: Option<bool>,
    /// See [`FileFacts::constant_syntax`].
    pub(crate) constant_syntax:
        Option<Vec<crate::analysis::syntax::constant_items::ConstantSyntax>>,
}

/// A borrowed ordered view; it cannot outlive or retain an index generation.
pub struct FactSlice<'a, T> {
    arena: &'a [T],
    order: Option<&'a [FactId<T>]>,
}

// Equality follows the exposed sequence, not arena layout or membership IDs.
// Independently built/cached generations may store equal facts at different offsets.
impl<T: PartialEq> PartialEq for FactSlice<'_, T> {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}
impl<T: Eq> Eq for FactSlice<'_, T> {}
impl<T: std::fmt::Debug> std::fmt::Debug for FactSlice<'_, T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_list().entries(self.iter()).finish()
    }
}

impl<T> Copy for FactSlice<'_, T> {}
impl<T> Clone for FactSlice<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<'a, T> FactSlice<'a, T> {
    pub fn from_slice(facts: &'a [T]) -> Self {
        Self {
            arena: facts,
            order: None,
        }
    }
    pub fn iter(&self) -> FactIter<'a, T> {
        FactIter {
            inner: match self.order {
                Some(order) => FactIterState::Indexed {
                    arena: self.arena,
                    order: order.iter(),
                },
                None => FactIterState::Dense(self.arena.iter()),
            },
        }
    }
    pub fn len(&self) -> usize {
        self.order.map_or(self.arena.len(), <[_]>::len)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn get(&self, position: usize) -> Option<&'a T> {
        match self.order {
            Some(order) => order.get(position).map(|&id| &self.arena[id.offset]),
            None => self.arena.get(position),
        }
    }
    pub fn at(&self, position: usize) -> &'a T {
        match self.order {
            Some(order) => &self.arena[order[position].offset],
            None => &self.arena[position],
        }
    }
    pub fn first(&self) -> Option<&'a T> {
        self.get(0)
    }
}
#[derive(Clone)]
pub struct FactIter<'a, T> {
    inner: FactIterState<'a, T>,
}
#[derive(Clone)]
enum FactIterState<'a, T> {
    Dense(std::slice::Iter<'a, T>),
    Indexed {
        arena: &'a [T],
        order: std::slice::Iter<'a, FactId<T>>,
    },
}
impl<'a, T> Iterator for FactIter<'a, T> {
    type Item = &'a T;
    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            FactIterState::Dense(iter) => iter.next(),
            FactIterState::Indexed { arena, order } => order.next().map(|&id| &arena[id.offset]),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        match &self.inner {
            FactIterState::Dense(iter) => iter.size_hint(),
            FactIterState::Indexed { order, .. } => order.size_hint(),
        }
    }
}
impl<T> DoubleEndedIterator for FactIter<'_, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            FactIterState::Dense(iter) => iter.next_back(),
            FactIterState::Indexed { arena, order } => {
                order.next_back().map(|&id| &arena[id.offset])
            }
        }
    }
}
impl<T> ExactSizeIterator for FactIter<'_, T> {}
impl<'a, T> IntoIterator for FactSlice<'a, T> {
    type Item = &'a T;
    type IntoIter = FactIter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a, T> IntoIterator for &FactSlice<'a, T> {
    type Item = &'a T;
    type IntoIter = FactIter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T> Index<usize> for FactSlice<'_, T> {
    type Output = T;
    fn index(&self, position: usize) -> &T {
        match self.order {
            Some(order) => &self.arena[order[position].offset],
            None => &self.arena[position],
        }
    }
}
impl<T: serde::Serialize> serde::Serialize for FactSlice<'_, T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileFactsView<'a> {
    data: &'a FileData,
    pub functions: FactSlice<'a, FunctionFact>,
    pub tests: FactSlice<'a, TestFact>,
}
impl<'a> FileFactsView<'a> {
    pub fn data(&self) -> &'a FileData {
        self.data
    }
}
impl Deref for FileFactsView<'_> {
    type Target = FileData;
    fn deref(&self) -> &FileData {
        self.data
    }
}
impl serde::Serialize for FileFactsView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Attached encoding, identical to `FileFacts`: children keep spans
        // into `source` when they share its allocation (detached
        // `FunctionFact` serialization would inline them instead), and
        // arena children from a foreign allocation inline their text.
        let functions: Vec<FunctionFactWire> = self
            .functions
            .iter()
            .map(|fact| FunctionFactWire::attached(fact, &self.source))
            .collect();
        let tests: Vec<TestFactWire> = self
            .tests
            .iter()
            .map(|fact| TestFactWire::attached(fact, &self.source))
            .collect();
        let probe_shapes: Vec<ProbeShapeFactWire> = self
            .probe_shapes
            .iter()
            .map(|fact| ProbeShapeFactWire::attached(fact, &self.source))
            .collect();
        let mut state = serializer.serialize_struct("FileFacts", 15)?;
        state.serialize_field("path", &self.path)?;
        state.serialize_field("functions", &functions)?;
        state.serialize_field("tests", &tests)?;
        state.serialize_field("returns", &self.returns)?;
        state.serialize_field("literals", &self.literals)?;
        state.serialize_field("probe_shapes", &probe_shapes)?;
        state.serialize_field("used_lexical_fallback", &self.used_lexical_fallback)?;
        state.serialize_field("module_declarations", &self.module_declarations)?;
        state.serialize_field(
            "unresolved_property_macros",
            &self.unresolved_property_macros,
        )?;
        state.serialize_field("verus_guard_facts", &self.verus_guard_facts)?;
        state.serialize_field("source", self.source.as_ref())?;
        state.serialize_field("item_scopes", &self.item_scopes)?;
        state.serialize_field("macro_candidates", &self.macro_candidates)?;
        state.serialize_field("external_docs", &self.external_docs)?;
        state.serialize_field("constant_syntax", &self.constant_syntax)?;
        state.end()
    }
}

#[derive(Clone, Copy)]
pub struct IndexFiles<'a> {
    index: &'a RustIndex,
}
impl<'a> IndexFiles<'a> {
    #[cfg(test)]
    pub fn at(&self, path: &Path) -> FileFactsView<'a> {
        self.index.file_view(&self.index.files[path])
    }
    #[track_caller]
    pub fn get_key_value(&self, path: &Path) -> Option<(&'a PathBuf, FileFactsView<'a>)> {
        let found = self.index.files.get_key_value(path);
        crate::analysis::probe_read_trace::file(path, found.is_some());
        found.map(|(key, file)| (key, self.index.file_view(file)))
    }
    #[track_caller]
    pub fn get(&self, path: &Path) -> Option<FileFactsView<'a>> {
        let found = self.index.files.get(path);
        crate::analysis::probe_read_trace::file(path, found.is_some());
        found.map(|file| self.index.file_view(file))
    }
    #[track_caller]
    pub fn iter(
        &self,
    ) -> impl DoubleEndedIterator<Item = (&'a PathBuf, FileFactsView<'a>)> + ExactSizeIterator + use<'a>
    {
        crate::analysis::probe_read_trace::universe(
            crate::analysis::probe_read_trace::Universe::Files,
        );
        let index = self.index;
        index
            .files
            .iter()
            .map(move |(path, file)| (path, index.file_view(file)))
    }
    #[track_caller]
    pub fn values(
        &self,
    ) -> impl DoubleEndedIterator<Item = FileFactsView<'a>> + ExactSizeIterator + use<'a> {
        self.iter().map(|(_, file)| file)
    }
    #[cfg(test)]
    pub fn keys(
        &self,
    ) -> impl DoubleEndedIterator<Item = &'a PathBuf> + ExactSizeIterator + use<'a> {
        self.index.files.keys()
    }
    #[track_caller]
    pub fn len(&self) -> usize {
        crate::analysis::probe_read_trace::universe(
            crate::analysis::probe_read_trace::Universe::Files,
        );
        self.index.files.len()
    }
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.index.files.is_empty()
    }
    #[cfg(test)]
    pub fn contains_key(&self, path: &Path) -> bool {
        self.index.files.contains_key(path)
    }
}
impl PartialEq for IndexFiles<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}
impl Eq for IndexFiles<'_> {}
impl std::fmt::Debug for IndexFiles<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_map().entries(self.iter()).finish()
    }
}
impl serde::Serialize for IndexFiles<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.len()))?;
        for (path, file) in self.iter() {
            map.serialize_entry(path, &file)?;
        }
        map.end()
    }
}

const SLACK_CHECKPOINT_STRIDE: usize = 4096;

/// The doc examples of one index ([`RustIndex::doctest_sources`]).
pub(crate) struct DoctestSources(BTreeMap<(PathBuf, usize), (String, std::sync::Arc<str>)>);

impl RustIndex {
    /// Whether `file`'s package is known to be on edition 2018 or later, where
    /// a `use` path may start at a name in scope (#21740). `false` when that
    /// is not established.
    pub(crate) fn has_relative_imports(&self, file: &std::path::Path) -> bool {
        let Some(root) = self.workspace_root.as_deref() else {
            return false;
        };
        let Ok(mut memo) = self.relative_imports_memo.lock() else {
            return false;
        };
        *memo.entry(file.to_path_buf()).or_insert_with(|| {
            crate::analysis::test_stub::owning_package_is_2018_or_later(root, file)
        })
    }

    /// Registration provenance survives later policy changes to a generated
    /// fact. It is not interpretation authority: consumers must separately
    /// require the exact receipt before crediting that property.
    pub(crate) fn is_registered_proptest(&self, test: &TestFact) -> bool {
        self.proptest_receipts.contains_key(&(
            test.file.clone(),
            test.start_line,
            test.name.clone(),
        ))
    }

    /// A generation-owned interpretation of an exact provider-bound property.
    /// Raw/cached/deserialized TestFacts cannot manufacture this authority.
    pub(crate) fn proptest_source(&self, test: &TestFact) -> Option<(&str, usize)> {
        self.proptest_receipt(test)
            .map(|receipt| (receipt.source.as_ref(), receipt.line_offset))
    }

    /// The normalized body keeps the original file-root namespace. This is
    /// the same private registration receipt used for assertion admission.
    pub(crate) fn proptest_name_scopes(
        &self,
        test: &TestFact,
    ) -> Option<std::sync::Arc<crate::analysis::syntax::NameScopes>> {
        self.proptest_receipt(test)
            .map(|receipt| std::sync::Arc::clone(&receipt.name_scopes))
    }

    /// One proved singleton input, supplied only with the exact live property
    /// receipt. This does not rewrite its String or shared-borrow type.
    pub(crate) fn proptest_singleton_value(&self, test: &TestFact) -> Option<(&str, &str)> {
        self.proptest_receipt(test)?
            .singleton_value
            .as_ref()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }

    fn proptest_receipt(&self, test: &TestFact) -> Option<&super::proptest::ProptestReceipt> {
        self.proptest_receipts
            .get(&(test.file.clone(), test.start_line, test.name.clone()))
            .filter(|receipt| &receipt.test == test)
    }

    /// Crate names whose glob imports the trusted-macro scan treats as
    /// workspace-owned: `macro_owned_crates` when the build computed it,
    /// else `package_names` (an index assembled without a manifest walk).
    pub(crate) fn macro_scope_crates(&self) -> &BTreeSet<String> {
        if self.macro_owned_crates.is_empty() {
            &self.package_names
        } else {
            &self.macro_owned_crates
        }
    }
}

impl RustIndex {
    /// The forwarded-closure limit the helper-credit pass recorded for one
    /// test (#9981), when its helper asserts after forwarding the test's
    /// closure to a call that pass cannot show runs it.
    pub(crate) fn forwarded_callback_limit(
        &self,
        file: &Path,
        start_line: usize,
        name: &str,
    ) -> Option<&super::test_helpers::ForwardedCallbackLimit> {
        self.forwarded_callback_limits
            .get(&(file.to_path_buf(), start_line, name.to_string()))
    }

    /// Crate names of the workspace's own members: `workspace_crates` when
    /// the build computed it, else `package_names`.
    pub(crate) fn workspace_member_crates(&self) -> &BTreeSet<String> {
        if self.workspace_crates.is_empty() {
            &self.package_names
        } else {
            &self.workspace_crates
        }
    }
}

impl RustIndex {
    #[track_caller]
    pub fn functions(&self) -> FactSlice<'_, FunctionFact> {
        crate::analysis::probe_read_trace::universe(
            crate::analysis::probe_read_trace::Universe::Functions,
        );
        FactSlice {
            arena: &self.function_facts,
            order: Some(&self.function_order),
        }
    }
    /// This index's doc examples, for an index built later of the same files
    /// at another time ([`Self::adopt_doctests`]).
    pub(crate) fn doctest_sources(&self) -> DoctestSources {
        DoctestSources(self.doctest_sources.clone())
    }

    /// Read the doc examples of another index of the same files at another
    /// time as this index's own. Each is a crate of its own in that index's
    /// lines.
    pub(crate) fn adopt_doctests(&mut self, sources: DoctestSources) {
        self.doctest_sources = sources.0;
    }

    /// The synthetic source of `test` when it is a registered doc example
    /// (`facts::doctests`), else `None`. The source declares one `#[test]`
    /// function named [`super::DOCTEST_FUNCTION_NAME`] spanning the test's
    /// lines; the name check keeps an ordinary test that happens to share
    /// the key from borrowing it.
    pub(crate) fn doctest_source(&self, test: &TestFact) -> Option<&str> {
        if self.doctest_sources.is_empty() {
            return None;
        }
        self.doctest_sources
            .get(&(test.file.clone(), test.start_line))
            .filter(|(name, _)| *name == test.name)
            .map(|(_, source)| &**source)
    }

    #[track_caller]
    pub fn tests(&self) -> FactSlice<'_, TestFact> {
        crate::analysis::probe_read_trace::universe(
            crate::analysis::probe_read_trace::Universe::Tests,
        );
        FactSlice {
            arena: &self.test_facts,
            order: Some(&self.test_order),
        }
    }
    /// The test fact at `position` of [`Self::tests`], read as that one fact
    /// rather than as the whole set. Positions come from a candidate list the
    /// caller already holds, so the read depends on the fact it returns.
    #[track_caller]
    pub fn test_at(&self, position: usize) -> &TestFact {
        let test = &self.test_facts[self.test_order[position]];
        crate::analysis::probe_read_trace::test(&test.file, test.start_line, &test.name);
        test
    }
    pub fn files(&self) -> IndexFiles<'_> {
        IndexFiles { index: self }
    }
    fn file_view<'a>(&'a self, file: &'a IndexedFileFacts) -> FileFactsView<'a> {
        FileFactsView {
            data: &file.data,
            functions: FactSlice {
                arena: &self.function_facts,
                order: Some(&file.functions),
            },
            tests: FactSlice {
                arena: &self.test_facts,
                order: Some(&file.tests),
            },
        }
    }
    /// Insert each supplied occurrence once. Shared membership is explicit;
    /// equal names, coordinates and bodies never collapse two occurrences.
    pub fn insert_file(&mut self, path: PathBuf, facts: FileFacts, flat: bool) {
        self.execution_module_parents = None;
        self.unresolved_module_declaration = false;
        self.skipped_rust_sources = std::sync::OnceLock::new();
        self.cfg_kani_module_files.clear();
        self.cargo_test_skipped_files.clear();
        self.clear_function_derived_memos();
        self.bump_membership_revision();
        let FileFacts {
            path: fact_path,
            functions,
            tests,
            returns,
            literals,
            probe_shapes,
            used_lexical_fallback,
            module_declarations,
            unresolved_property_macros,
            verus_guard_facts,
            role_provenance,
            source,
            item_scopes,
            macro_candidates,
            external_docs,
            constant_syntax,
        } = facts;
        // Allocate handle storage explicitly: an in-place map collection can retain
        // the much larger FunctionFact source allocation for these small IDs.
        let mut function_ids = Vec::with_capacity(functions.len());
        for fact in functions {
            function_ids.push(self.function_facts.allocate(fact));
        }
        let functions = function_ids;
        let tests = tests
            .into_iter()
            .map(|fact| self.test_facts.allocate(fact))
            .collect::<Vec<_>>();
        self.function_positions
            .resize(self.function_facts.len(), usize::MAX);
        self.test_positions
            .resize(self.test_facts.len(), usize::MAX);
        if flat {
            for &id in &functions {
                self.function_positions[id.offset] = self.function_order.len();
                self.function_order.push(id);
            }
            for &id in &tests {
                self.test_positions[id.offset] = self.test_order.len();
                self.test_order.push(id);
            }
        }
        self.files.insert(
            path,
            IndexedFileFacts {
                data: FileData {
                    path: fact_path,
                    returns,
                    literals,
                    probe_shapes,
                    used_lexical_fallback,
                    module_declarations,
                    unresolved_property_macros,
                    verus_guard_facts,
                    role_provenance,
                    source,
                    item_scopes,
                    macro_candidates,
                    external_docs,
                    constant_syntax,
                },
                functions,
                tests,
            },
        );
    }
    #[cfg(test)]
    pub(crate) fn insert_file_only(&mut self, path: PathBuf, facts: FileFacts) {
        self.clear_function_derived_memos();
        self.insert_file(path, facts, false);
    }
    pub fn push_function(&mut self, fact: FunctionFact) {
        // Per-index memos (such as the function-name buckets) index function
        // order, so a new function invalidates them.
        self.clear_function_derived_memos();
        self.bump_membership_revision();
        let id = self.function_facts.allocate(fact);
        self.function_positions
            .resize(self.function_facts.len(), usize::MAX);
        self.function_positions[id.offset] = self.function_order.len();
        self.function_order.push(id);
    }
    pub fn push_test(&mut self, fact: TestFact) {
        // Per-index memos read the test set (the production-caller tables).
        self.call_identity_memos.clear();
        self.bump_membership_revision();
        let id = self.test_facts.allocate(fact);
        self.test_positions
            .resize(self.test_facts.len(), usize::MAX);
        self.test_positions[id.offset] = self.test_order.len();
        self.test_order.push(id);
    }
    pub(crate) fn remove_file(&mut self, path: &Path) -> bool {
        self.bump_membership_revision();
        let Some(removed) = self.files.remove(path) else {
            return false;
        };
        self.clear_function_derived_memos();
        self.execution_module_parents = None;
        self.unresolved_module_declaration = false;
        self.skipped_rust_sources = std::sync::OnceLock::new();
        self.cfg_kani_module_files.clear();
        self.cargo_test_skipped_files.clear();
        // Purge the flat memberships too: `finalize` keeps every record a
        // flat order names, so a removed file's tests and functions would
        // otherwise survive as evidence (and a changed file would appear
        // twice after its replacement is inserted). Filter by the removed
        // file's own memberships and by each fact's owning file, which also
        // covers flat-only records (role splits, `push_test`/`push_function`)
        // whose facts name the same file.
        let removed_functions: std::collections::BTreeSet<usize> =
            removed.functions.iter().map(|id| id.offset).collect();
        let removed_tests: std::collections::BTreeSet<usize> =
            removed.tests.iter().map(|id| id.offset).collect();
        self.function_order.retain(|id| {
            !removed_functions.contains(&id.offset)
                && self.function_facts[*id].file.as_path() != path
        });
        self.test_order.retain(|id| {
            !removed_tests.contains(&id.offset) && self.test_facts[*id].file.as_path() != path
        });
        self.non_utf8_sources.remove(path);
        // The file's doctest sources die with it: a re-inserted file must
        // register its examples from its new bytes, never the old text.
        self.doctest_sources
            .retain(|(file, _), _| file.as_path() != path);
        self.proptest_receipts
            .retain(|(file, _, _), _| file.as_path() != path);
        self.proptest_metadata_failures
            .retain(|(file, _, _), _| file.as_path() != path);
        self.bolero_receipts
            .retain(|(file, _, _), _| file.as_path() != path);
        self.forwarded_callback_limits
            .retain(|(file, _, _), _| file.as_path() != path);
        // Positions follow the retained orders; rebuild them now so slot
        // lookups never answer from the pre-removal layout.
        self.function_positions.clear();
        self.function_positions
            .resize(self.function_facts.len(), usize::MAX);
        for (position, id) in self.function_order.iter().enumerate() {
            self.function_positions[id.offset] = position;
        }
        self.test_positions.clear();
        self.test_positions
            .resize(self.test_facts.len(), usize::MAX);
        for (position, id) in self.test_order.iter().enumerate() {
            self.test_positions[id.offset] = position;
        }
        true
    }
    /// Drop records unreachable from either view, preserving every surviving
    /// occurrence and each view's order. No source or earlier generation is pinned.
    pub(super) fn finalize(&mut self) -> Result<(), String> {
        crate::analysis::cancellation::checkpoint()?;
        self.validate_memberships()?;
        crate::analysis::cancellation::checkpoint()?;
        compact(
            &mut self.function_facts,
            &mut self.function_order,
            self.files.values_mut().map(|file| &mut file.functions),
        );
        crate::analysis::cancellation::checkpoint()?;
        compact(
            &mut self.test_facts,
            &mut self.test_order,
            self.files.values_mut().map(|file| &mut file.tests),
        );
        crate::analysis::cancellation::checkpoint()?;
        self.refresh_memberships()?;
        crate::analysis::cancellation::checkpoint()?;
        self.release_build_slack()?;
        crate::analysis::cancellation::checkpoint()
    }
    /// The parse producers push facts one at a time, so every growable
    /// buffer ends up with spare capacity: about a quarter of a cold
    /// workspace index. A finished index never grows, so give the spare back.
    ///
    /// Cancellation is checked every [`SLACK_CHECKPOINT_STRIDE`] facts, so a
    /// superseded analysis stops within a bounded slice of the pass.
    fn release_build_slack(&mut self) -> Result<(), String> {
        self.release_build_slack_in_strides(SLACK_CHECKPOINT_STRIDE)
    }

    /// The stride is a parameter so a test can cross several checkpoints
    /// without building a multi-thousand-fact index.
    fn release_build_slack_in_strides(&mut self, stride: usize) -> Result<(), String> {
        self.function_order.shrink_to_fit();
        self.test_order.shrink_to_fit();
        self.function_positions.shrink_to_fit();
        self.test_positions.shrink_to_fit();
        self.function_facts.records.shrink_to_fit();
        for (visited, fact) in self.function_facts.iter_mut().enumerate() {
            if visited % stride == 0 {
                crate::analysis::cancellation::checkpoint()?;
            }
            fact.name.shrink_to_fit();
            fact.calls.shrink_capacity_if_unique();
            fact.returns.shrink_to_fit();
            fact.literals.shrink_capacity_if_unique();
            fact.attrs.shrink_capacity_if_unique();
            fact.impl_attrs.shrink_to_fit();
            fact.nested_fn_names.shrink_capacity_if_unique();
            fact.let_bindings.shrink_capacity_if_unique();
            for call in fact.calls.iter_mut_if_unique() {
                call.name.shrink_to_fit();
            }
            for ret in &mut fact.returns {
                ret.text.shrink_to_fit();
            }
            for literal in fact.literals.iter_mut_if_unique() {
                literal.value.shrink_to_fit();
            }
            for attr in fact.attrs.iter_mut_if_unique() {
                attr.shrink_to_fit();
            }
            for attr in &mut fact.impl_attrs {
                attr.shrink_to_fit();
            }
            for name in fact.nested_fn_names.iter_mut_if_unique() {
                name.shrink_to_fit();
            }
            for binding in fact.let_bindings.iter_mut_if_unique() {
                binding.name.shrink_to_fit();
            }
        }
        self.test_facts.records.shrink_to_fit();
        for (visited, fact) in self.test_facts.iter_mut().enumerate() {
            if visited % stride == 0 {
                crate::analysis::cancellation::checkpoint()?;
            }
            fact.name.shrink_to_fit();
            fact.calls.shrink_capacity_if_unique();
            fact.assertions.shrink_to_fit();
            fact.literals.shrink_capacity_if_unique();
            fact.attrs.shrink_capacity_if_unique();
            fact.nested_fn_names.shrink_capacity_if_unique();
            fact.let_bindings.shrink_capacity_if_unique();
            for call in fact.calls.iter_mut_if_unique() {
                call.name.shrink_to_fit();
            }
            for assertion in &mut fact.assertions {
                assertion.text.shrink_to_fit();
                assertion.observed_tokens.shrink_to_fit();
                for token in &mut assertion.observed_tokens {
                    token.shrink_to_fit();
                }
            }
            for literal in fact.literals.iter_mut_if_unique() {
                literal.value.shrink_to_fit();
            }
            for attr in fact.attrs.iter_mut_if_unique() {
                attr.shrink_to_fit();
            }
            for name in fact.nested_fn_names.iter_mut_if_unique() {
                name.shrink_to_fit();
            }
            for binding in fact.let_bindings.iter_mut_if_unique() {
                binding.name.shrink_to_fit();
            }
        }
        for (visited, file) in self.files.values_mut().enumerate() {
            if visited % stride == 0 {
                crate::analysis::cancellation::checkpoint()?;
            }
            file.functions.shrink_to_fit();
            file.tests.shrink_to_fit();
            file.data.returns.shrink_to_fit();
            file.data.literals.shrink_to_fit();
            file.data.probe_shapes.shrink_to_fit();
            for ret in &mut file.data.returns {
                ret.text.shrink_to_fit();
            }
            for literal in &mut file.data.literals {
                literal.value.shrink_to_fit();
            }
            file.data.module_declarations.shrink_to_fit();
            file.data.unresolved_property_macros.shrink_to_fit();
            file.data.role_provenance.edges.shrink_to_fit();
            for edge in &mut file.data.role_provenance.edges {
                edge.declaration.shrink_to_fit();
            }
        }
        Ok(())
    }
    pub(super) fn validate_memberships(&self) -> Result<(), String> {
        validate(
            &self.function_facts,
            self.function_order
                .iter()
                .chain(self.files.values().flat_map(|file| file.functions.iter())),
            "function",
        )?;
        validate(
            &self.test_facts,
            self.test_order
                .iter()
                .chain(self.files.values().flat_map(|file| file.tests.iter())),
            "test",
        )
    }
}

fn compact<'a, T: 'a>(
    arena: &mut FactArena<T>,
    flat: &mut [FactId<T>],
    local: impl Iterator<Item = &'a mut Vec<FactId<T>>>,
) {
    let mut memberships = local.collect::<Vec<_>>();
    let mut live = vec![false; arena.len()];
    for &id in flat
        .iter()
        .chain(memberships.iter().flat_map(|ids| ids.iter()))
    {
        live[id.offset] = true;
    }
    let mut remap = vec![0; arena.len()];
    let mut next = 0;
    for (id, &keep) in live.iter().enumerate() {
        if keep {
            remap[id] = next;
            next += 1;
        }
    }
    let mut old = 0;
    arena.records.retain(|_| {
        let keep = live[old];
        old += 1;
        keep
    });
    for id in flat
        .iter_mut()
        .chain(memberships.iter_mut().flat_map(|ids| ids.iter_mut()))
    {
        *id = FactId::new(remap[id.offset]);
    }
}

impl serde::Serialize for RustIndex {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("RustIndex", 10)?;
        state.serialize_field("files", &self.files())?;
        state.serialize_field("tests", &self.tests())?;
        state.serialize_field("functions", &self.functions())?;
        state.serialize_field("package_names", &self.package_names)?;
        state.serialize_field("include_parents", &self.include_parents)?;
        state.serialize_field("include_limitations", &self.include_limitations)?;
        state.serialize_field("non_utf8_sources", &self.non_utf8_sources)?;
        state.serialize_field("harness_subjects", &self.harness_subjects)?;
        state.serialize_field("harness_limitations", &self.harness_limitations)?;
        state.serialize_field("workspace_authority", &self.workspace_authority)?;
        state.end()
    }
}

impl Deref for IndexedFileFacts {
    type Target = FileData;
    fn deref(&self) -> &FileData {
        &self.data
    }
}
impl std::ops::DerefMut for IndexedFileFacts {
    fn deref_mut(&mut self) -> &mut FileData {
        &mut self.data
    }
}

impl RustIndex {
    /// Construct independent occurrence views supplied by callers. Unlike parser
    /// insertion, an expanded DTO carries no alias identity. Equal payloads in
    /// independent views are therefore not guessed to be the same occurrence.
    pub(crate) fn from_owned(owned: OwnedRustIndex) -> Self {
        let OwnedRustIndex {
            files,
            tests,
            functions,
            package_names,
            include_parents,
            include_limitations,
            non_utf8_sources,
            include_targets,
            harness_subjects,
            harness_limitations,
            workspace_authority,
        } = owned;
        let mut index = Self {
            package_names,
            include_parents,
            include_limitations,
            non_utf8_sources,
            include_targets,
            harness_subjects,
            harness_limitations,
            workspace_authority,
            ..Self::default()
        };
        for function in functions {
            index.push_function(function);
        }
        for test in tests {
            index.push_test(test);
        }
        for (path, facts) in files {
            index.insert_file(path, facts, false);
        }
        index
    }
    pub(crate) fn owned_file(&self, path: &Path) -> Option<FileFacts> {
        let file = self.files().get(path)?;
        let FileData {
            path,
            returns,
            literals,
            probe_shapes,
            used_lexical_fallback,
            module_declarations,
            unresolved_property_macros,
            verus_guard_facts,
            role_provenance,
            source,
            item_scopes,
            macro_candidates,
            external_docs,
            constant_syntax,
        } = file.data().clone();
        Some(FileFacts {
            path,
            functions: file.functions.iter().cloned().collect(),
            tests: file.tests.iter().cloned().collect(),
            returns,
            literals,
            probe_shapes,
            used_lexical_fallback,
            module_declarations,
            unresolved_property_macros,
            verus_guard_facts,
            role_provenance,
            source,
            item_scopes,
            macro_candidates,
            external_docs,
            constant_syntax,
        })
    }
    #[cfg(test)]
    pub(crate) fn reverse_flat_membership(&mut self) -> Result<(), String> {
        self.function_order.reverse();
        self.test_order.reverse();
        self.refresh_memberships()
    }
    #[cfg(test)]
    pub(crate) fn function_at_mut(&mut self, position: usize) -> &mut FunctionFact {
        self.clear_verified_polling_helpers_memo();
        self.bump_membership_revision();
        &mut self.function_facts[self.function_order[position]]
    }
    #[cfg(test)]
    pub(crate) fn test_at_mut(&mut self, position: usize) -> &mut TestFact {
        self.bump_membership_revision();
        &mut self.test_facts[self.test_order[position]]
    }
    #[cfg(test)]
    pub(crate) fn replace_functions(&mut self, facts: Vec<FunctionFact>) {
        self.function_order.clear();
        self.function_positions.fill(usize::MAX);
        self.extend_functions(facts);
    }
    #[cfg(test)]
    pub(crate) fn replace_tests(&mut self, facts: Vec<TestFact>) {
        self.test_order.clear();
        self.test_positions.fill(usize::MAX);
        self.extend_tests(facts);
    }
    #[cfg(test)]
    pub fn file_data_mut(&mut self, path: &Path) -> Option<&mut FileData> {
        self.clear_verified_polling_helpers_memo();
        self.bump_membership_revision();
        self.files.get_mut(path).map(|file| &mut file.data)
    }
    #[cfg(test)]
    pub fn extend_functions(&mut self, facts: impl IntoIterator<Item = FunctionFact>) {
        self.clear_function_derived_memos();
        for fact in facts {
            self.push_function(fact);
        }
    }
    #[cfg(test)]
    pub fn extend_tests(&mut self, facts: impl IntoIterator<Item = TestFact>) {
        self.clear_function_derived_memos();
        for fact in facts {
            self.push_test(fact);
        }
    }
    /// Reconcile the existing flat and containing-file role selection laws.
    /// Aligned roles keep one record. Only a genuine semantic disagreement
    /// creates a distinct normalized flat occurrence; equal keys never alias
    /// unrelated records and ordinary parser-produced facts do not split.
    pub(super) fn apply_function_roles(
        &mut self,
        flat_updates: impl IntoIterator<Item = (FactId<FunctionFact>, FunctionSourceRole)>,
        local_updates: impl IntoIterator<Item = (FactId<FunctionFact>, FunctionSourceRole)>,
    ) {
        // Per-index memos read function roles (the production-caller tables).
        self.clear_function_derived_memos();
        self.bump_membership_revision();
        let count = self.function_facts.len();
        let mut flat_roles = vec![None; count];
        let mut local_roles = vec![None; count];
        let mut in_flat = vec![false; count];
        let mut in_local = vec![false; count];
        for (id, role) in flat_updates {
            flat_roles[id.offset] = Some(role);
        }
        for (id, role) in local_updates {
            local_roles[id.offset] = Some(role);
        }
        for id in &self.function_order {
            in_flat[id.offset] = true;
        }
        for id in self.files.values().flat_map(|file| &file.functions) {
            in_local[id.offset] = true;
        }
        let mut splits = BTreeMap::new();
        for offset in 0..count {
            let id = FactId::new(offset);
            let original = self.function_facts[id].source_role;
            let flat = flat_roles[offset].unwrap_or(original);
            let local = local_roles[offset].unwrap_or(original);
            if in_flat[offset] && in_local[offset] && flat != local {
                let mut distinct = self.function_facts[id].clone();
                distinct.source_role = flat;
                let replacement = self.function_facts.allocate(distinct);
                splits.insert(id, replacement);
                if original != local {
                    self.function_facts[id].source_role = local;
                }
            } else {
                let role = if in_local[offset] {
                    local
                } else if in_flat[offset] {
                    flat
                } else {
                    continue;
                };
                if original != role {
                    self.function_facts[id].source_role = role;
                }
            }
        }
        if !splits.is_empty() {
            for id in &mut self.function_order {
                if let Some(&replacement) = splits.get(id) {
                    *id = replacement;
                }
            }
        }
    }
    pub(super) fn live_function_ids(&self) -> Vec<FactId<FunctionFact>> {
        let mut active = vec![false; self.function_facts.len()];
        for &id in self
            .function_order
            .iter()
            .chain(self.files.values().flat_map(|file| file.functions.iter()))
        {
            active[id.offset] = true;
        }
        active
            .into_iter()
            .enumerate()
            .filter(|(_, live)| *live)
            .map(|(offset, _)| FactId::new(offset))
            .collect()
    }
    pub(super) fn refresh_memberships(&mut self) -> Result<(), String> {
        crate::analysis::cancellation::checkpoint()?;
        self.validate_memberships()?;
        self.bump_membership_revision();
        self.function_positions.clear();
        self.function_positions
            .resize(self.function_facts.len(), usize::MAX);
        self.test_positions.clear();
        self.test_positions
            .resize(self.test_facts.len(), usize::MAX);
        for (position, id) in self.function_order.iter().enumerate().rev() {
            if position.is_multiple_of(1024) {
                crate::analysis::cancellation::checkpoint()?;
            }
            self.function_positions[id.offset] = position;
        }
        for (position, id) in self.test_order.iter().enumerate().rev() {
            if position.is_multiple_of(1024) {
                crate::analysis::cancellation::checkpoint()?;
            }
            self.test_positions[id.offset] = position;
        }
        Ok(())
    }
    fn bump_membership_revision(&mut self) {
        self.membership_revision = self.membership_revision.saturating_add(1);
    }
    fn clear_function_derived_memos(&mut self) {
        self.call_identity_memos.clear();
        self.blanket_proxy_call_names = std::sync::OnceLock::new();
        self.verified_polling_helpers_memo = std::sync::OnceLock::new();
    }
    #[cfg(test)]
    fn clear_verified_polling_helpers_memo(&mut self) {
        self.verified_polling_helpers_memo = std::sync::OnceLock::new();
    }

    #[cfg(test)]
    pub(crate) fn record_polling_helper_discovery_scan(&self) {
        self.polling_helper_discovery_scans.increment();
    }

    #[cfg(test)]
    pub(crate) fn take_polling_helper_discovery_scans(&self) -> usize {
        self.polling_helper_discovery_scans.take()
    }

    pub(crate) fn storage_identity(&self) -> (usize, usize, u64) {
        (
            self.test_facts.as_ptr() as usize,
            self.function_facts.as_ptr() as usize,
            self.membership_revision,
        )
    }
    pub(crate) fn test_slot(&self, test: &TestFact) -> Option<usize> {
        if self.membership_revision == u64::MAX {
            return None;
        }
        slot_in(&self.test_facts, &self.test_positions, test)
    }
    pub(crate) fn function_slot(&self, function: &FunctionFact) -> Option<usize> {
        if self.membership_revision == u64::MAX {
            return None;
        }
        slot_in(&self.function_facts, &self.function_positions, function)
    }
    /// Mutate each reachable record exactly once, including flat-only and
    /// file-only records. The closure never has to mirror a write to a view.
    pub(crate) fn for_each_test_mut(&mut self, mut apply: impl FnMut(&mut TestFact)) {
        self.bump_membership_revision();
        let mut active = vec![false; self.test_facts.len()];
        for &id in self
            .test_order
            .iter()
            .chain(self.files.values().flat_map(|file| file.tests.iter()))
        {
            active[id.offset] = true;
        }
        for (fact, active) in self.test_facts.iter_mut().zip(active) {
            if active {
                apply(fact);
            }
        }
    }
}
impl<'de> serde::Deserialize<'de> for RustIndex {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let owned = OwnedRustIndex::deserialize(deserializer)?;
        let mut index = Self::from_owned(owned);
        index.finalize().map_err(serde::de::Error::custom)?;
        Ok(index)
    }
}

#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;

// The existing run-scoped memo keys by flat occurrence, including detached
// rejection. Arena ownership changes the backing layout, not this identity law.
fn slot_in<T>(arena: &[T], positions: &[usize], item: &T) -> Option<usize> {
    let size = std::mem::size_of::<T>();
    if size == 0 {
        return None;
    }
    let offset = (item as *const T as usize).checked_sub(arena.as_ptr() as usize)?;
    if offset % size != 0 {
        return None;
    }
    let slot = offset / size;
    if !arena
        .get(slot)
        .is_some_and(|candidate| std::ptr::eq(candidate, item))
    {
        return None;
    }
    positions
        .get(slot)
        .copied()
        .filter(|&position| position != usize::MAX)
}
