//! Tests a `TestCase` subclass inherits from a mixin written in a sibling
//! test module (#17852, #6650).
//!
//! `class LRUCacheTest(unittest.TestCase, CacheTestMixin)` in
//! `tests/test_lru.py`, with `from . import CacheTestMixin` and the mixin in
//! `tests/__init__.py`: unittest runs every `test*` member of the mixin as
//! `tests.test_lru.LRUCacheTest.test_x`. Per-file extraction cannot see that
//! (#4562 covered same-file mixins only), so the mixin's discriminating tests
//! went unrelated and a same-name call on another class was the only
//! related test.
//!
//! Each half stays in the module whose facts it needs, so the per-file fact
//! store remains content-keyed on one file:
//!
//! - the mixin's module reads its uncollected classes' `test*` members as
//!   tests of that class, with that module's imports, helpers and module
//!   facts (`collect_exported_mixin_tests`), since Python runs an inherited
//!   method in the module that defines it;
//! - the consumer's module records the base name, the members its own class
//!   and local bases already define, and the class and module controls the
//!   runner applies to whatever it collects from the class
//!   (`imported_mixin_uses`).
//!
//! This pass joins them. It fails closed: the base must be bound once by a
//! `from` import that names exactly one sibling module file in the consumer's
//! own directory, and the mixin must be that module's only binding of its
//! name. The joined test keeps `file`, `line` and body where they are written
//! and records the consumer's module in `collected_from`, which the runnable
//! selector and pytest collection rules read.

use super::PythonImport;
use super::PythonTest;
use super::source_utils::normalized_path;
use super::test_activation::PythonActivationControl;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One collected class's first opaque base, bound by a `from` import.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonImportedMixinUse {
    /// The top-level `TestCase` subclass that inherits the base.
    pub(super) consumer: String,
    /// The `from` import binding the base name where the class is defined.
    pub(super) base: PythonImport,
    /// `test*` members the class or a local base earlier in its method
    /// resolution order defines: the mixin's members of these names never run.
    pub(super) claimed: Vec<String>,
    /// The class's and its module's activation controls.
    pub(super) activation_controls: Vec<PythonActivationControl>,
    /// Whether the class lists a unittest case class before the mixin, so
    /// `TestCase`'s own members win over the mixin's.
    pub(super) case_first: bool,
    /// Members the class or a local base computes when it runs; an inherited
    /// test that reads one compares against a value neither module settles.
    pub(super) computed: Vec<String>,
    /// The class's (and local ancestors') decorator names.
    pub(super) decorators: Vec<String>,
}

/// What a mixin's module offers the workspace pass.
#[derive(Clone, Debug, Default)]
pub(super) struct ExportedMixins {
    /// The `test*` members of its uncollected classes.
    pub(super) tests: Vec<PythonTest>,
    /// The classes of those that override what the runner calls
    /// (`mixin_run_hooks::overrides_the_runner`).
    pub(super) overriding: Vec<String>,
}

/// Append, after `tests`, a copy of each exported mixin test for every
/// consumer class that inherits it. `uses` and `exported` are keyed by the
/// workspace-relative file that recorded them; the order is the workspace's
/// file order, then the consumer's.
pub(super) fn attach_imported_mixin_tests(
    tests: &mut Vec<PythonTest>,
    uses: &[(PathBuf, Vec<PythonImportedMixinUse>)],
    exported: &BTreeMap<PathBuf, ExportedMixins>,
    module_exists: impl Fn(&Path) -> bool,
) {
    for (consumer_file, file_uses) in uses {
        for mixin_use in file_uses {
            let Some(module) = sibling_module(consumer_file, &mixin_use.base, &module_exists)
            else {
                continue;
            };
            let Some(mixins) = exported.get(&module) else {
                continue;
            };
            let prefix = format!("{}.", mixin_use.base.imported);
            let claimed: BTreeSet<&str> = mixin_use.claimed.iter().map(String::as_str).collect();
            let overridden =
                !mixin_use.case_first && mixins.overriding.contains(&mixin_use.base.imported);
            for test in &mixins.tests {
                let Some(member) = test.qualified_name.strip_prefix(&prefix) else {
                    continue;
                };
                if member != test.name || claimed.contains(member) {
                    continue;
                }
                let mut inherited = test.clone();
                inherited.qualified_name = format!("{}.{member}", mixin_use.consumer);
                inherited.collected_from = Some(consumer_file.clone());
                inherited
                    .activation_controls
                    .extend(mixin_use.activation_controls.iter().cloned());
                if overridden
                    || super::mixin_run_hooks::reads_a_member(&test.body_text, &mixin_use.computed)
                {
                    inherited
                        .activation_controls
                        .push(super::test_activation::inherited_run_control());
                }
                inherited
                    .decorators
                    .extend(mixin_use.decorators.iter().cloned());
                tests.push(inherited);
            }
        }
    }
}

/// The one module file the import names, when it sits in the consumer's own
/// directory: `from . import M` (`tests/__init__.py`) or `from .base import
/// M` (`tests/base.py`). A name that both a module file and a package could
/// supply, or a module in another directory (whose conftest chain differs
/// from the consumer's), is not read.
fn sibling_module(
    consumer_file: &Path,
    base: &PythonImport,
    module_exists: &impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let dir = normalized_path(consumer_file.parent()?);
    let module_path = base.source_module.replace('.', "/");
    if module_path.is_empty() || module_path.split('/').any(str::is_empty) {
        return None;
    }
    let candidates: Vec<PathBuf> = [
        PathBuf::from(format!("{module_path}/__init__.py")),
        PathBuf::from(format!("{module_path}.py")),
    ]
    .into_iter()
    .filter(|path| module_exists(path))
    .collect();
    let [module] = candidates.as_slice() else {
        return None;
    };
    (normalized_path(module.parent()?) == dir).then(|| module.clone())
}
