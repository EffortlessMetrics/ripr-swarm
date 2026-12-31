//! A module's own `__getattr__` (PEP 562, #23403).
//!
//! ```python
//! # pkg/__init__.py              # tests/test_packaging.py
//! def __getattr__(name): ...     assert pkg.__version__ == "1.0"
//! ```
//!
//! Python calls it for a name the module does not have, so nobody writes the
//! call. The names other files ask the module for in vain lead to it.

use super::super::related_tests::owner_module_paths;
use super::{CallerReachIndex, ModuleNames, Place, Uses, first_name};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// What every module has without defining it.
const GIVEN: [&str; 11] = [
    "__annotations__",
    "__builtins__",
    "__cached__",
    "__class__",
    "__dict__",
    "__doc__",
    "__file__",
    "__loader__",
    "__name__",
    "__path__",
    "__spec__",
];

impl CallerReachIndex<'_> {
    /// The names that other files take from the module `file` and that it does
    /// not have. A star import may bring any name, so it leaves none.
    pub(super) fn served_names(&self, file: &Path) -> Vec<Place> {
        let Some(module) = self.module(file) else {
            return Vec::new();
        };
        if module
            .imports
            .iter()
            .any(|import| import.name.as_deref() == Some("*"))
        {
            return Vec::new();
        }
        let mut served = BTreeSet::new();
        for dotted in owner_module_paths(file) {
            if self.modules.get(&dotted).map(|it| it.as_path()) != Some(file) {
                continue;
            }
            let mut asked = BTreeSet::new();
            let parent = dotted.rsplit_once('.').map(|(parent, _)| parent);
            let importers: BTreeSet<&PathBuf> = [Some(dotted.as_str()), parent]
                .into_iter()
                .flatten()
                .filter_map(|module| self.importers.get(module))
                .flatten()
                .copied()
                .filter(|importer| importer.as_path() != file)
                .collect();
            for importer in importers {
                if let Some(names) = self.module(importer) {
                    names.asked_of(&dotted, &mut asked);
                }
            }
            asked.retain(|name| {
                !GIVEN.contains(&name.as_str())
                    && !module.has(name)
                    && !self.modules.contains_key(&format!("{dotted}.{name}"))
            });
            served.extend(asked);
        }
        // One that the module quotes says the most: `if name != "__version__"`.
        let quoted = |name: &String| {
            self.sources.get(file).is_some_and(|source| {
                ['"', '\'']
                    .iter()
                    .any(|quote| source.contains(&format!("{quote}{name}{quote}")))
            })
        };
        let (first, last): (Vec<_>, Vec<_>) = served.into_iter().partition(quoted);
        first
            .into_iter()
            .chain(last)
            .map(|name| Place {
                file: file.to_path_buf(),
                name,
                member: None,
                owner: false,
            })
            .collect()
    }
}

impl ModuleNames {
    fn has(&self, name: &str) -> bool {
        self.definitions.iter().any(|defined| defined.name == name)
            || self
                .imports
                .iter()
                .any(|import| first_name(&import.local) == name)
    }

    /// The names this file imports from the module `dotted`, or reads off it.
    fn asked_of(&self, dotted: &str, asked: &mut BTreeSet<String>) {
        for import in &self.imports {
            let path = match &import.name {
                None => import.module.clone(),
                Some(name) if import.module == dotted => {
                    if name != "*" {
                        asked.insert(name.clone());
                    }
                    continue;
                }
                Some(name) => format!("{}.{name}", import.module),
            };
            if path == dotted {
                asked.extend(
                    self.all_uses()
                        .flat_map(|uses| &uses.reads)
                        .filter(|(base, _)| *base == import.local)
                        .map(|(_, name)| name.clone()),
                );
            }
        }
    }

    fn all_uses(&self) -> impl Iterator<Item = &Uses> {
        let defined = self.definitions.iter().flat_map(|defined| {
            let members = defined.members.iter().map(|(_, uses)| uses);
            [&defined.uses].into_iter().chain(members)
        });
        [&self.loose].into_iter().chain(defined)
    }
}
