use super::owner_module_paths;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Dotted module paths of rival definitions for one function name, shared
/// across every free-function owner with that name (#20761).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct RivalDefinitionsForName {
    pub(super) entries: Arc<[(PathBuf, Arc<[String]>)]>,
    /// For each entry, whether its file is named like a test
    /// (`tests/helpers.py`), see `rivals_that_count` (#20405).
    pub(super) named_like_test: Arc<[bool]>,
}

/// Per-owner view of [`RivalDefinitionsForName`] that filters out the owner's
/// file at read time instead of cloning every rival path onto each owner.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct RivalDefinitionModules {
    owner_file: PathBuf,
    shared: Option<Arc<RivalDefinitionsForName>>,
    legacy: Vec<String>,
}

impl RivalDefinitionModules {
    pub(in crate::analysis::language::python) fn clear(&mut self) {
        self.owner_file.clear();
        self.shared = None;
        self.legacy.clear();
    }

    pub(in crate::analysis::language::python) fn attach(
        &mut self,
        owner_file: PathBuf,
        shared: Arc<RivalDefinitionsForName>,
    ) {
        self.owner_file = owner_file;
        self.shared = Some(shared);
        self.legacy.clear();
    }

    #[cfg(test)]
    pub(in crate::analysis::language::python) fn shared(
        &self,
    ) -> Option<&Arc<RivalDefinitionsForName>> {
        self.shared.as_ref()
    }

    pub(in crate::analysis::language::python) fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }

    #[cfg(test)]
    pub(in crate::analysis::language::python) fn contains(&self, module: &str) -> bool {
        self.iter().any(|path| path == module)
    }

    pub(in crate::analysis::language::python) fn iter(&self) -> RivalDefinitionModuleIter<'_> {
        RivalDefinitionModuleIter {
            owner_file: &self.owner_file,
            shared: self.shared.as_deref(),
            legacy: &self.legacy,
            legacy_index: 0,
            shared_file_index: 0,
            shared_path_index: 0,
        }
    }

    /// Like [`Self::iter`], each path with whether its file is named like a
    /// test.
    pub(in crate::analysis::language::python) fn iter_with_kind(
        &self,
    ) -> impl Iterator<Item = (&str, bool)> {
        let legacy = self.legacy.iter().map(|path| (path.as_str(), false));
        let shared = self.shared.iter().flat_map(|shared| {
            shared
                .entries
                .iter()
                .zip(shared.named_like_test.iter())
                .filter(|((file, _), _)| *file != self.owner_file)
                .flat_map(|((_, paths), named)| paths.iter().map(|path| (path.as_str(), *named)))
        });
        legacy.chain(shared)
    }

    pub(in crate::analysis::language::python) fn collect_modules(&self) -> Vec<String> {
        self.iter().map(str::to_string).collect()
    }
}

pub(in crate::analysis::language::python) struct RivalDefinitionModuleIter<'a> {
    owner_file: &'a Path,
    shared: Option<&'a RivalDefinitionsForName>,
    legacy: &'a [String],
    legacy_index: usize,
    shared_file_index: usize,
    shared_path_index: usize,
}

impl<'a> Iterator for RivalDefinitionModuleIter<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        if self.legacy_index < self.legacy.len() {
            let next = &self.legacy[self.legacy_index];
            self.legacy_index += 1;
            return Some(next.as_str());
        }
        let shared = self.shared?;
        while self.shared_file_index < shared.entries.len() {
            let (file, paths) = &shared.entries[self.shared_file_index];
            if file.as_path() == self.owner_file {
                self.shared_file_index += 1;
                self.shared_path_index = 0;
                continue;
            }
            if self.shared_path_index < paths.len() {
                let next = &paths[self.shared_path_index];
                self.shared_path_index += 1;
                return Some(next.as_str());
            }
            self.shared_file_index += 1;
            self.shared_path_index = 0;
        }
        None
    }
}

pub(in crate::analysis::language::python) mod serde_impl {
    use super::RivalDefinitionModules;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::path::PathBuf;

    pub fn serialize<S>(value: &RivalDefinitionModules, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        value.collect_modules().serialize(serializer)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<RivalDefinitionModules, D::Error>
    where
        D: Deserializer<'de>,
    {
        let legacy = Vec::<String>::deserialize(deserializer)?;
        Ok(RivalDefinitionModules {
            owner_file: PathBuf::new(),
            shared: None,
            legacy,
        })
    }
}

/// Freeze module paths for one file once so every owner of that file shares
/// the same allocation.
pub(in crate::analysis::language::python) fn rival_module_paths_for_file(
    file: &Path,
) -> Arc<[String]> {
    Arc::from(owner_module_paths(file).into_boxed_slice())
}
