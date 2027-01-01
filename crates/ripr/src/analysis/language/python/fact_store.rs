//! Persistent, content-keyed per-file Python fact store (#10914).
//!
//! `check` in a Python workspace extracted source facts from every workspace
//! file on every run, so a warm run paid a cold run's parse cost (pandas:
//! 1,545 files, ~1.6 s of a ~5 s run on 4 cores). This module is the Python
//! twin of the TypeScript store (RIPR-SPEC-0363, `typescript/fact_store.rs`):
//! one envelope per workspace file holds the facts `extract_source_facts`
//! derived from it, so a warm run serves untouched files from disk.
//!
//! Reuse is keyed on CONTENT, never on a stat tuple: the filename binds the
//! schema, the analyzer identity, the normalized path and a hash of the
//! source bytes, and the envelope repeats them with the workspace-root hash.
//! Extraction reads nothing but `(path, source)`, so equal keys mean equal
//! facts.
//!
//! The diff-mode pass never reads the per-statement `facts` list, so the
//! store leaves it out (it was most of a naive envelope). The imports every
//! owner of a file shares, and the imports and rebinding facts tests of one
//! file repeat, are stored once per distinct value. Debug builds re-extract
//! every served file and assert the served facts equal the fresh ones.
//!
//! Integrity is the seam_cache contract: an unkeyed semantic digest over the
//! serialized envelope; a tampered or truncated entry fails it and is
//! corrupt-ignored, never served.

use super::module_constants::{
    PythonModuleConstant, PythonModuleInstance, PythonModuleSubclass, PythonTestRebinding,
};
use super::module_value::ForeignWrites;
use super::source_facts::PythonSourceFacts;
use super::value_helpers::PythonValueHelper;
use super::{PythonImport, normalized_path};
use crate::analysis::seam_cache::{self, CacheLayer, CacheLoad};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// On-disk schema version of a `python-file-facts` envelope. The rule for
/// moving it is under "When to bump" below.
///
/// History of the earlier bumps; do not add to it.
/// `11`: each file records `<module>.<attr>` writes so a test-module
/// constant another file rebinds is not credited (#11424). `10` entries
/// lack that fact.
/// `12`: each assertion records the outer callee of an independent nested
/// call equality for per-finding exact reading (#9814). `11` entries lack it.
/// `13`: each file records pytest collection-config facts for uncollected tests (#11527). `12` entries lack them.
/// `14`: a nested function owner records whether its enclosing body calls it
/// (`nested_called_by_parent`, #12141). `13` entries lack the fact.
/// `15`: each file records its fixture-substitution scope (#11542). `14`
/// entries lack it.
/// `16`: each module owner's foreign writes record the package `__init__.py`
/// submodule-name shadows (#11135). `15` entries lack them.
/// `17`: `nested_called_by_parent` ignores calls from unused defs, classes and
/// lambdas under compound blocks and fails closed on a name defined twice
/// (#12197). `16` entries may still hold the over-credited value.
/// `18`: a nested function owner records whether the enclosing body only calls
/// it as an expression statement (`nested_result_discarded`, #12182). `17`
/// entries lack the fact.
/// `19`: entries are framed as a digest header over the stored body bytes
/// and verified over those bytes on read; `18` entries embed the digest in
/// the body and need a re-serialization to verify, so they are not read.
/// `20`: a class or module `__test__` binding records whether it is the
/// literal `False` (a test that never runs) or an unresolved binding; `19`
/// entries name both the same way.
/// `21`: a literal-`False` switch re-enabled elsewhere is unresolved, a loop
/// or aliased rebinding of a test name and a test class with a base outside
/// the file are recorded under their own control names; `20` entries lack
/// them.
/// `22`: a skip whose decorator name the file rebinds and a hidden-`TestCase`
/// class marker applied after the class collection error are recorded; `21`
/// entries lack them.
/// `23`: a test whose decorators include a non-mark wrapper and a module skip
/// called through a rebound root are recorded under their own control names;
/// `22` entries lack them.
/// `24`: the wrapper marker is recorded on every test with a non-mark
/// decorator, not only beside its own controls, and an attribute-patched
/// module skip root is withheld; `23` entries lack both.
/// `25`: a function records a single direct class return for validated
/// factory discovery; `24` entries lack that return-identity evidence.
/// `26`: try-body assertions respect ordered, binding-checked exception
/// handlers; older entries may omit a re-raised assertion or credit an unknown handler.
/// `27`: a bare boolean assertion records its plain-name arguments and whether
/// the test settled each as a pytest parametrize argname (#15310); `26` entries
/// drop such calls, so a parametrized bare assertion stays smoke.
/// `28`: each test records the same-file value helpers its body calls
/// (#15350); older entries lack them, so the helper never relates the test.
/// `29`: a handler whose every decorator is a static route decorator records
/// its bare callees (#14150); older entries leave them empty, so a helper the
/// handler calls never relates through the route.
/// `30`: an unread pytest case ID limits collection evidence for its module (#16324).
/// `31`: record final literal callee bindings and limit ID failure to
/// demonstrably invalid values or failed evaluation (#16324).
/// `32`: import-time collection controls follow the chosen literal Boolean
/// branch in module and class bodies (#16324).
/// `33`: a test file records the bindings the derived-expectation pass reads
/// (#12515); older entries lack them, so that pass parsed every such file again.
/// `34`: each test records the names its file spells outside test functions
/// (`outside_test_names`, #16973); `33` entries lack them.
/// `35`: a unittest bare boolean call is recorded when its own class reaches
/// only stock `TestCase` assertions, judged per class (#17331); `34` entries
/// drop it in any file where some other class has an unseen base.
/// `36`: a method's same-class callees follow a local bound to its class
/// (`cls = type(self)`, #17472); `35` entries lack those callees.
/// `37`: each test also records the value helpers its own class defines as
/// methods and its body calls as `self.<name>(...)` (#18924); `36` entries
/// lack them, so such a helper never relates the test.
/// `38`: a test's value helpers leave out one it calls only in an uninvoked
/// `lambda`, a helper's text blanks its unconsumed generators and methods
/// called on literals, and an `async def` test records its class's helpers
/// (#19530); `37` entries differ on each.
/// `39`: each assertion records whether a unittest truthiness call's class
/// visibly keeps unittest's own asserts (#17344, #17880); `38` entries lack
/// it.
/// `40`: each owner records the names it calls through a local alias
/// (`alias_callees`, #19035); `39` entries lack them, so the caller walk
/// makes no edge through such a call.
/// `42`: a bare boolean call on a method records its receiver
/// (`bare_bool_call.receiver`, #18687); `40` entries lack it. `41` is
/// reserved by another open PR (#17949).
/// `43`: each function owner records the imports of its own body that it
/// calls (`local_import_callees`, #19926); `42` entries lack them, so a
/// caller that imports the helper inside its body makes no cross-module edge.
/// `44`: tests record the module's instance globals and plain subclasses, and
/// a class-body function records whether every path of it returns `cls(...)`
/// (#18811); `43` entries lack them, so a repair card for a method run on such
/// a receiver would stay withheld.
/// `45`: each test records the source of the same-module and same-class
/// helpers it calls (`replacing_helpers`, #19495); `44` entries lack them, so
/// a helper that replaces the owner method on its receiver is not read.
///
/// **When to bump (#20594).** A new, renamed or retyped fact field needs no
/// new number. An entry's file name and its envelope both bind
/// [`crate::build_identity::cache_identity`]: the commit of a clean checkout
/// or of a packaged crate, a digest of the sources for a dirty or commit-less
/// release build, and a value unique to the process otherwise. Builds from
/// different commits or different digested sources therefore never share an
/// entry, and this build is not served another build's field layout
/// (`an_entry_from_another_build_is_never_served`). Bump when the part read
/// across builds changes: the framing (`<digest>\n<json>`), the leading
/// `analyzer_version` field the retention prune reads, or the directory
/// layout. A known case the identity does not separate: a packaged crate edited
/// after packaging keeps its recorded commit, so a patch applied that way
/// which changes a fact field must change this number too.
pub(crate) const PYTHON_FILE_FACT_SCHEMA_VERSION: &str = "45";

/// Approximate per-run ceiling on newly persisted fact bytes. The parse
/// already happened by store time, so exhausting the budget only skips the
/// write. The files it skips are the large ones, which finish extraction last
/// and cost the next run most, so a whole large project must fit: pydantic-ai
/// (3,548 files) stores 465 MB. The store ends at the same size either way; a
/// smaller budget only spreads it over more slow runs (#20855).
const MAX_STORE_BYTES_PER_RUN: usize = 512 * 1024 * 1024;

/// Digest domain binding the envelope's identity and served fields. Distinct
/// from every seam_cache domain so a cross-layer copy can never validate.
const ENVELOPE_DIGEST_DOMAIN: &str = "ripr-cache:PythonFileFactEnvelope:v1";

/// Identity of one persisted file fact set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PythonFileFactKey {
    schema_version: String,
    analyzer_version: String,
    file_path: String,
    content_hash: String,
    workspace_root_hash: String,
}

impl PythonFileFactKey {
    pub(super) fn new(relative: &Path, source: &str, workspace_root: &Path) -> Self {
        Self {
            schema_version: PYTHON_FILE_FACT_SCHEMA_VERSION.to_string(),
            analyzer_version: crate::build_identity::cache_identity().to_string(),
            file_path: normalized_path(relative),
            content_hash: seam_cache::hash_str(source),
            workspace_root_hash: seam_cache::hash_str(&workspace_root.to_string_lossy()),
        }
    }

    /// Entry filename: FNV-1a 64 over NUL-joined admission fields, stable
    /// across Rust releases. The root hash stays out, as in the TypeScript
    /// store.
    fn filename(&self) -> String {
        Self::filename_for(&self.file_path, &self.content_hash)
    }

    fn filename_for(file_path: &str, content_hash: &str) -> String {
        let parts = [
            PYTHON_FILE_FACT_SCHEMA_VERSION,
            crate::build_identity::cache_identity(),
            file_path,
            content_hash,
        ];
        format!(
            "{:016x}.json",
            seam_cache::fnv1a_64(parts.join("\0").as_bytes())
        )
    }
}

/// The facts as stored: the per-statement list is dropped, and the fields
/// owners and tests repeat are interned into per-file tables.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct StoredFacts {
    facts: PythonSourceFacts,
    owner_imports: Interned<Vec<PythonImport>>,
    test_imports: Interned<Vec<PythonImport>>,
    test_rebindings: Interned<PythonTestRebinding>,
    /// The module-level lists every rebinding of a file repeats (#10914:
    /// pandas test files hold hundreds of distinct per-test rebindings).
    rebinding_modules: Interned<RebindingModuleLists>,
    test_value_helpers: ValueHelperTable,
    /// Owner fields the workspace pass fills after the store is read (the
    /// foreign writes) or that every function of a module repeats (its module
    /// objects, rebound names and constants).
    owner_foreign_writes: Interned<ForeignWrites>,
    owner_module_objects: Interned<Arc<Vec<String>>>,
    owner_module_rebound_names: Interned<Arc<Vec<String>>>,
    owner_opaque_rebound_names: Interned<Arc<Vec<String>>>,
    owner_module_constants: Interned<Vec<PythonModuleConstant>>,
}

/// The module-level lists shared by a test and its rebinding facts.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct RebindingModuleLists {
    module_classes: Arc<Vec<super::local_receivers::TestModuleClass>>,
    module_names: Arc<Vec<String>>,
    module_bound: Arc<Vec<String>>,
    noncallable_literals: Arc<Vec<String>>,
    attributes: Arc<Vec<String>>,
    module_instances: Arc<Vec<PythonModuleInstance>>,
    module_subclasses: Arc<Vec<PythonModuleSubclass>>,
    module_constants: Arc<Vec<PythonModuleConstant>>,
    module_approx_bands: Arc<Vec<PythonModuleConstant>>,
    class_constants: Arc<Vec<super::module_constants::PythonClassConstant>>,
    class_constant_overrides: Arc<Vec<(String, String)>>,
    helper_names: Arc<Vec<String>>,
    #[serde(default)]
    helper_callees: Arc<std::collections::HashMap<String, Vec<String>>>,
    outside_test_names: Option<Arc<Vec<String>>>,
    #[serde(default)]
    names_outside_read_helpers: Option<Arc<Vec<String>>>,
    #[serde(default)]
    names_outside_called_helpers: Option<Arc<Vec<String>>>,
    #[serde(default)]
    import_parts: Arc<Vec<String>>,
    rewritten_names: Arc<Vec<String>>,
}

/// The file's distinct value helpers and, per test, the indexes of the ones it
/// calls. Many tests call one helper, each with its text and its imports.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct ValueHelperTable {
    values: Vec<Arc<PythonValueHelper>>,
    tests: Vec<Vec<usize>>,
}

impl ValueHelperTable {
    fn intern(tests: impl Iterator<Item = Vec<Arc<PythonValueHelper>>>) -> Self {
        let mut table = Self::default();
        for helpers in tests {
            let interned = Interned::intern_into(&mut table.values, helpers.into_iter());
            table.tests.push(interned);
        }
        table
    }

    /// The helpers of each test in order, or `None` when the table does not
    /// cover `count` tests or an index names no helper.
    fn expand(&self, count: usize) -> Option<Vec<Vec<Arc<PythonValueHelper>>>> {
        if self.tests.len() != count {
            return None;
        }
        self.tests
            .iter()
            .map(|indexes| {
                indexes
                    .iter()
                    .map(|index| self.values.get(*index).cloned())
                    .collect()
            })
            .collect()
    }
}

/// Distinct values and, per item, the index of its value.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Interned<T> {
    values: Vec<T>,
    indexes: Vec<usize>,
}

impl<T: PartialEq> Interned<T> {
    fn intern(items: impl Iterator<Item = T>) -> Self {
        let mut values = Vec::new();
        let indexes = Self::intern_into(&mut values, items);
        Self { values, indexes }
    }

    /// The index of each item in `values`, which gains the ones it lacks.
    fn intern_into(values: &mut Vec<T>, items: impl Iterator<Item = T>) -> Vec<usize> {
        items
            .map(
                |item| match values.iter().rposition(|value| *value == item) {
                    Some(index) => index,
                    None => {
                        values.push(item);
                        values.len() - 1
                    }
                },
            )
            .collect()
    }
}

impl<T: Clone> Interned<T> {
    /// The value of each item in order, or `None` when the table does not
    /// cover `count` items.
    fn expand(&self, count: usize) -> Option<Vec<T>> {
        if self.indexes.len() != count {
            return None;
        }
        self.indexes
            .iter()
            .map(|index| self.values.get(*index).cloned())
            .collect()
    }
}

impl StoredFacts {
    fn from_facts(facts: &PythonSourceFacts) -> Self {
        let mut facts = facts.clone();
        facts.facts.clear();
        let owner_imports = Interned::intern(facts.owners.iter_mut().map(|owner| {
            let imports = owner.imports.to_vec();
            owner.imports = super::shared_list::SharedList::default();
            imports
        }));
        let test_imports = Interned::intern(
            facts
                .tests
                .iter_mut()
                .map(|test| std::mem::take(&mut test.imports)),
        );
        let rebinding_modules = Interned::intern(facts.tests.iter_mut().map(|test| {
            let rebinding = &mut test.constant_rebinding;
            RebindingModuleLists {
                module_classes: std::mem::take(&mut test.module_classes),
                module_names: std::mem::take(&mut rebinding.module_names),
                module_bound: std::mem::take(&mut rebinding.module_bound),
                noncallable_literals: std::mem::take(&mut rebinding.noncallable_literals),
                attributes: std::mem::take(&mut rebinding.attributes),
                module_instances: std::mem::take(&mut rebinding.module_instances),
                module_subclasses: std::mem::take(&mut rebinding.module_subclasses),
                module_constants: std::mem::take(&mut rebinding.module_constants),
                module_approx_bands: std::mem::take(&mut rebinding.module_approx_bands),
                class_constants: std::mem::take(&mut rebinding.class_constants),
                class_constant_overrides: std::mem::take(&mut rebinding.class_constant_overrides),
                helper_names: std::mem::take(&mut rebinding.helper_names),
                helper_callees: std::mem::take(&mut rebinding.helper_callees),
                outside_test_names: std::mem::take(&mut rebinding.outside_test_names),
                names_outside_read_helpers: std::mem::take(
                    &mut rebinding.names_outside_read_helpers,
                ),
                names_outside_called_helpers: std::mem::take(
                    &mut rebinding.names_outside_called_helpers,
                ),
                import_parts: std::mem::take(&mut rebinding.import_parts),
                rewritten_names: std::mem::take(&mut rebinding.rewritten_names),
            }
        }));
        let test_value_helpers = ValueHelperTable::intern(
            facts
                .tests
                .iter_mut()
                .map(|test| std::mem::take(&mut test.value_helpers)),
        );
        let test_rebindings = Interned::intern(
            facts
                .tests
                .iter_mut()
                .map(|test| std::mem::take(&mut test.constant_rebinding)),
        );
        let owner_foreign_writes = Interned::intern(
            facts
                .owners
                .iter_mut()
                .map(|owner| std::mem::take(&mut owner.foreign_writes)),
        );
        let owner_module_objects = Interned::intern(
            facts
                .owners
                .iter_mut()
                .map(|owner| std::mem::take(&mut owner.class_facts.module_objects)),
        );
        let owner_module_rebound_names = Interned::intern(
            facts
                .owners
                .iter_mut()
                .map(|owner| std::mem::take(&mut owner.class_facts.module_rebound_names)),
        );
        let owner_opaque_rebound_names = Interned::intern(
            facts
                .owners
                .iter_mut()
                .map(|owner| std::mem::take(&mut owner.class_facts.opaque_module_rebound_names)),
        );
        let owner_module_constants = Interned::intern(
            facts
                .owners
                .iter_mut()
                .map(|owner| std::mem::take(&mut owner.module_constants)),
        );
        Self {
            facts,
            owner_imports,
            test_imports,
            test_rebindings,
            rebinding_modules,
            test_value_helpers,
            owner_foreign_writes,
            owner_module_objects,
            owner_module_rebound_names,
            owner_opaque_rebound_names,
            owner_module_constants,
        }
    }

    /// The facts with every interned field restored, or `None` when a table
    /// does not match the owner or test count.
    fn into_facts(self) -> Option<PythonSourceFacts> {
        let Self {
            mut facts,
            owner_imports,
            test_imports,
            test_rebindings,
            rebinding_modules,
            test_value_helpers,
            owner_foreign_writes,
            owner_module_objects,
            owner_module_rebound_names,
            owner_opaque_rebound_names,
            owner_module_constants,
        } = self;
        let owner_imports = owner_imports.expand(facts.owners.len())?;
        let owner_foreign_writes = owner_foreign_writes.expand(facts.owners.len())?;
        let owner_module_objects = owner_module_objects.expand(facts.owners.len())?;
        let owner_module_rebound_names = owner_module_rebound_names.expand(facts.owners.len())?;
        let owner_opaque_rebound_names = owner_opaque_rebound_names.expand(facts.owners.len())?;
        let owner_module_constants = owner_module_constants.expand(facts.owners.len())?;
        let test_imports = test_imports.expand(facts.tests.len())?;
        let test_rebindings = test_rebindings.expand(facts.tests.len())?;
        let rebinding_modules = rebinding_modules.expand(facts.tests.len())?;
        let test_value_helpers = test_value_helpers.expand(facts.tests.len())?;
        let owner_rebound_names = owner_module_rebound_names
            .into_iter()
            .zip(owner_opaque_rebound_names);
        for (((((owner, imports), foreign_writes), module_objects), rebound), constants) in facts
            .owners
            .iter_mut()
            .zip(owner_imports)
            .zip(owner_foreign_writes)
            .zip(owner_module_objects)
            .zip(owner_rebound_names)
            .zip(owner_module_constants)
        {
            owner.imports = super::shared_list::SharedList::from(imports);
            owner.foreign_writes = foreign_writes;
            owner.class_facts.module_objects = module_objects;
            (
                owner.class_facts.module_rebound_names,
                owner.class_facts.opaque_module_rebound_names,
            ) = rebound;
            owner.module_constants = constants;
        }
        for ((((test, imports), mut rebinding), lists), value_helpers) in facts
            .tests
            .iter_mut()
            .zip(test_imports)
            .zip(test_rebindings)
            .zip(rebinding_modules)
            .zip(test_value_helpers)
        {
            let RebindingModuleLists {
                module_classes,
                module_names,
                module_bound,
                noncallable_literals,
                attributes,
                module_instances,
                module_subclasses,
                module_constants,
                module_approx_bands,
                class_constants,
                class_constant_overrides,
                helper_names,
                helper_callees,
                outside_test_names,
                names_outside_read_helpers,
                names_outside_called_helpers,
                import_parts,
                rewritten_names,
            } = lists;
            test.module_classes = module_classes;
            rebinding.module_names = module_names;
            rebinding.module_bound = module_bound;
            rebinding.noncallable_literals = noncallable_literals;
            rebinding.attributes = attributes;
            rebinding.module_instances = module_instances;
            rebinding.module_subclasses = module_subclasses;
            rebinding.module_constants = module_constants;
            rebinding.module_approx_bands = module_approx_bands;
            rebinding.class_constants = class_constants;
            rebinding.class_constant_overrides = class_constant_overrides;
            rebinding.helper_names = helper_names;
            rebinding.helper_callees = helper_callees;
            rebinding.outside_test_names = outside_test_names;
            rebinding.names_outside_read_helpers = names_outside_read_helpers;
            rebinding.names_outside_called_helpers = names_outside_called_helpers;
            rebinding.import_parts = import_parts;
            rebinding.rewritten_names = rewritten_names;
            test.value_helpers = value_helpers;
            test.imports = imports;
            test.constant_rebinding = rebinding;
        }
        super::shared_list::reshare_owner_imports(&mut facts.owners);
        Some(facts)
    }
}

/// On-disk shape. The key fields are embedded so a read can verify identity
/// even though the filename already encodes a hash of the same fields.
#[derive(serde::Serialize, serde::Deserialize)]
struct PythonFileFactEnvelope {
    python_file_fact_schema_version: String,
    analyzer_version: String,
    file_path: String,
    content_hash: String,
    workspace_root_hash: String,
    stored: StoredFacts,
}

impl PythonFileFactEnvelope {
    fn new(key: &PythonFileFactKey, stored: StoredFacts) -> Self {
        Self {
            python_file_fact_schema_version: key.schema_version.clone(),
            analyzer_version: key.analyzer_version.clone(),
            file_path: key.file_path.clone(),
            content_hash: key.content_hash.clone(),
            workspace_root_hash: key.workspace_root_hash.clone(),
            stored,
        }
    }

    fn matches_key(&self, key: &PythonFileFactKey) -> bool {
        self.python_file_fact_schema_version == key.schema_version
            && self.analyzer_version == key.analyzer_version
            && self.file_path == key.file_path
            && self.content_hash == key.content_hash
            && self.workspace_root_hash == key.workspace_root_hash
    }

    /// Unsigned typed body binding identity and every served field in fixed
    /// order; a corruption check, not authentication (seam_cache, #7780).
    /// Production reads verify the framed header over the stored bytes;
    /// this re-serializing form is kept for tests that pin the two
    /// definitions to the same digest.
    #[cfg(test)]
    fn expected_digest(&self) -> Result<String, String> {
        seam_cache::semantic_body_digest(ENVELOPE_DIGEST_DOMAIN, self)
    }
}

/// Framed on-disk entry: `<digest>\n<body>`, where the digest is the
/// semantic digest of the exact body bytes that follow it. A warm read
/// verifies the bytes it already read; it never re-serializes the decoded
/// envelope to check integrity.
fn framed_entry_bytes(envelope: &PythonFileFactEnvelope) -> Result<Vec<u8>, String> {
    let body = serde_json::to_vec(envelope)
        .map_err(|err| format!("encode python file fact envelope failed: {err}"))?;
    let digest = seam_cache::semantic_digest_for_bytes(ENVELOPE_DIGEST_DOMAIN, &body);
    let mut bytes = Vec::with_capacity(digest.len() + 1 + body.len());
    bytes.extend_from_slice(digest.as_bytes());
    bytes.push(b'\n');
    bytes.extend_from_slice(&body);
    Ok(bytes)
}

fn parse_framed_entry(bytes: &[u8]) -> Result<PythonFileFactEnvelope, String> {
    let Some(sep) = bytes.iter().position(|byte| *byte == b'\n') else {
        return Err(
            "missing framed digest header; delete the cache entry and rerun `ripr check` to rebuild it"
                .to_owned(),
        );
    };
    let (header, body) = (&bytes[..sep], &bytes[sep + 1..]);
    let expected = seam_cache::semantic_digest_for_bytes(ENVELOPE_DIGEST_DOMAIN, body);
    if header != expected.as_bytes() {
        return Err("missing or mismatching semantic payload digest; delete the cache entry and rerun `ripr check` to rebuild it".to_owned());
    }
    serde_json::from_slice::<PythonFileFactEnvelope>(body)
        .map_err(|err| format!("decode failed: {err}"))
}

/// Names the entry file in a corrupt-load reason (#4383).
fn corrupt_entry<T>(path: &Path, reason: impl std::fmt::Display) -> CacheLoad<T> {
    CacheLoad::CorruptIgnored {
        reason: format!("{}: {reason}", path.display()),
    }
}

/// Content-keyed persistent store for one workspace's per-file Python facts.
/// Constructed once per analysis run; shared by the parallel fact workers.
pub(crate) struct PythonFileFactStore {
    /// The cache base whose directory-ness the #4918 probe checks: exactly
    /// two components above `dir`, as registered by `CacheLayer`.
    base: PathBuf,
    dir: PathBuf,
    unusable_base_reason: OnceLock<Option<String>>,
    remaining_store_bytes: AtomicUsize,
    /// Set once this instance has recorded a hit for the retention prune.
    use_noted: std::sync::Once,
}

impl PythonFileFactStore {
    pub(crate) fn at(workspace_root: &Path) -> Self {
        Self::at_base(&seam_cache::cache_base_dir(workspace_root))
    }

    /// Base-anchored constructor for cache maintenance.
    pub(crate) fn at_base(base: &Path) -> Self {
        let dir = seam_cache::cache_layer_versioned_dir(
            base,
            CacheLayer::PythonFileFacts,
            PYTHON_FILE_FACT_SCHEMA_VERSION,
        );
        let base = dir
            .ancestors()
            .nth(2)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| dir.clone());
        Self {
            base,
            dir,
            unusable_base_reason: OnceLock::new(),
            remaining_store_bytes: AtomicUsize::new(MAX_STORE_BYTES_PER_RUN),
            use_noted: std::sync::Once::new(),
        }
    }

    /// The entry directory, with whether storing there also creates
    /// subdirectories. Entry files are written directly in `dir`.
    pub(crate) fn entry_dir(&self) -> (PathBuf, bool) {
        (self.dir.clone(), false)
    }

    /// The shared build-retention policy (#7047) over this store's layout
    /// `{base}/python-file-facts/{schema}`, which `at_base` always builds.
    fn with_retention(&self, act: impl FnOnce(&seam_cache::BuildRetention<'_>)) {
        let Some(layer_dir) = self.dir.parent() else {
            return;
        };
        let read_build = seam_cache::analyzer_version_from_entry_prefix;
        act(&seam_cache::BuildRetention::new(
            &self.base,
            layer_dir.to_path_buf(),
            PYTHON_FILE_FACT_SCHEMA_VERSION,
            seam_cache::integer_schema_rank,
            &read_build,
        ));
    }

    /// Entries and bytes in this layer that this build never reads.
    pub(crate) fn reclaimable(&self) -> seam_cache::Reclaimable {
        let mut total = seam_cache::Reclaimable::default();
        self.with_retention(|retention| total = retention.reclaimable());
        total
    }

    #[cfg(test)]
    pub(crate) fn dir_path(&self) -> &Path {
        &self.dir
    }

    /// Entry file for `(relative, source)`.
    #[cfg(test)]
    pub(super) fn entry_path(&self, relative: &Path, source: &str) -> PathBuf {
        self.dir.join(PythonFileFactKey::filename_for(
            &normalized_path(relative),
            &seam_cache::hash_str(source),
        ))
    }

    /// `Some(reason)` when the cache base exists but is not usable. At most
    /// once per instance; a missing base stays `None`.
    pub(super) fn unusable_base_reason(&self) -> Option<&str> {
        self.unusable_base_reason
            .get_or_init(|| {
                seam_cache::cache_dir_not_a_directory_reason(&self.base)
                    .or_else(|| seam_cache::cache_base_untrusted_reason(&self.base))
                    // #17514: a layer directory linked outside the base.
                    .or_else(|| seam_cache::cache_store_dir_escape_reason(&self.base, &self.dir))
            })
            .as_deref()
    }

    /// Facts for `key`, admitted only when the envelope's embedded identity
    /// matches and its integrity digest validates. Corrupt entries are
    /// corrupt-ignored, never served; an absent entry is a plain miss.
    pub(super) fn load(&self, key: &PythonFileFactKey) -> CacheLoad<PythonSourceFacts> {
        if let Some(reason) = self.unusable_base_reason() {
            return CacheLoad::CorruptIgnored {
                reason: reason.to_owned(),
            };
        }
        let path = self.dir.join(key.filename());
        let bytes = match crate::bounded_input::read_cache_file(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return CacheLoad::Miss,
            Err(err) if err.kind() == std::io::ErrorKind::NotADirectory => {
                return CacheLoad::Miss;
            }
            Err(err) => return corrupt_entry(&path, format!("read failed: {err}")),
        };
        match parse_framed_entry(&bytes) {
            Ok(envelope) => {
                if !envelope.matches_key(key) {
                    return CacheLoad::Miss;
                }
                match envelope.stored.into_facts() {
                    Some(facts) => {
                        // A warm run never writes, so the hit itself marks
                        // this build as in use for the retention prune (#7047).
                        self.use_noted
                            .call_once(|| self.with_retention(|retention| retention.note_use()));
                        CacheLoad::Hit(facts)
                    }
                    None => corrupt_entry(&path, "interned table does not cover its items"),
                }
            }
            Err(reason) => corrupt_entry(&path, reason),
        }
    }

    /// Persist `facts` for `key` as one envelope. `Ok(false)` when the per-run
    /// byte budget is exhausted; `Err` on an IO or encode failure.
    pub(super) fn store(
        &self,
        key: &PythonFileFactKey,
        facts: &PythonSourceFacts,
    ) -> Result<bool, String> {
        if let Some(reason) = self.unusable_base_reason() {
            return Err(reason.to_owned());
        }
        let envelope = PythonFileFactEnvelope::new(key, StoredFacts::from_facts(facts));
        let bytes = framed_entry_bytes(&envelope)?;
        let approx_bytes = bytes.len();
        if self
            .remaining_store_bytes
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |remaining| {
                remaining.checked_sub(approx_bytes)
            })
            .is_err()
        {
            return Ok(false);
        }
        crate::atomic_file::create_cache_dir_all(&self.dir)
            .map_err(|err| format!("create python file fact cache dir failed: {err}"))?;
        crate::atomic_file::write_cache(
            &self.dir.join(key.filename()),
            &bytes,
            "python file fact cache",
        )?;
        self.with_retention(|retention| retention.prune_once());
        Ok(true)
    }
}

/// The facts a store hit must equal: a fresh extraction without the
/// per-statement list the store leaves out.
pub(super) fn served_view(mut facts: PythonSourceFacts) -> PythonSourceFacts {
    facts.facts.clear();
    facts
}

#[cfg(test)]
mod budget_tests;
#[cfg(test)]
mod tests;
