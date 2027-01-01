//! Which files define a free function of a given name (#8629).
//!
//! The local-rival reading ([`super::test_calls_only_through_local_rival_module`])
//! can only withhold an owner from a test whose own file defines a free
//! function with the owner's name. It is asked once per (owner, related test)
//! pair, and almost every pair fails that first condition. Answering it from
//! one pass over the index keeps those pairs from building a memo key (a hash
//! of the whole test body and three copied strings) and from scanning every
//! indexed function.

use crate::analysis::facts::FunctionContainer;
use crate::analysis::rust_index::RustIndex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Per file, the names (without `r#`) of its free functions that have a body.
#[derive(Default)]
pub(super) struct FreeFnFiles {
    by_file: OnceLock<HashMap<PathBuf, HashSet<String>>>,
}

impl FreeFnFiles {
    /// Whether `file` defines a free function with a body named `name`
    /// (`name` without `r#`). Reads the index once, on the first question.
    pub(super) fn defines(&self, index: &RustIndex, file: &Path, name: &str) -> bool {
        self.by_file
            .get_or_init(|| {
                let mut by_file: HashMap<PathBuf, HashSet<String>> = HashMap::new();
                for function in index.functions().iter() {
                    if function.item.container == FunctionContainer::Free && function.item.has_body
                    {
                        by_file
                            .entry(function.file.clone())
                            .or_default()
                            .insert(super::unraw_identifier(&function.name).to_string());
                    }
                }
                by_file
            })
            .get(file)
            .is_some_and(|names| names.contains(name))
    }
}
