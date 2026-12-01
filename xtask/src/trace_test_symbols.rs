//! Resolve authored Rust test references once per source file. Keep only declaration
//! names and explicit module paths; test execution and oracle strength are separate.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ra_ap_syntax::ast::{self, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, Edition, SourceFile};

#[derive(Default)]
pub(super) struct TestSymbols(BTreeMap<PathBuf, Declarations>);

#[derive(Default)]
struct Declarations {
    functions: BTreeSet<String>,
    leaf_names: BTreeSet<String>,
    // Top-level, out-of-line modules named by an owner-local reference (#16694).
    modules: BTreeMap<String, PathBuf>,
}

impl TestSymbols {
    fn declarations(&mut self, path: &Path) -> Result<&Declarations, String> {
        match self.0.entry(path.to_owned()) {
            std::collections::btree_map::Entry::Occupied(entry) => Ok(entry.into_mut()),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let source = std::fs::read_to_string(path)
                    .map_err(|err| format!("read {}: {err}", path.display()))?;
                let tree = SourceFile::parse(&source, Edition::CURRENT).tree();
                let mut declarations = Declarations::default();
                declarations.collect(tree.items(), "", path, &source);
                Ok(entry.insert(declarations))
            }
        }
    }

    pub(super) fn contains(&mut self, path: &Path, suffix: &str) -> Result<bool, String> {
        let declarations = self.declarations(path)?;
        if declarations.functions.contains(suffix) || declarations.leaf_names.contains(suffix) {
            return Ok(true);
        }
        let Some((module, name)) = suffix.split_once("::") else {
            return Ok(false);
        };
        if name.is_empty() || name.contains("::") {
            return Ok(false);
        }
        let Some(child) = declarations.modules.get(module).cloned() else {
            return Ok(false);
        };
        Ok(child.is_file() && self.declarations(&child)?.functions.contains(name))
    }
}

impl Declarations {
    fn insert_function(&mut self, prefix: &str, name: &str) {
        self.functions.insert(format!("{prefix}{name}"));
        if !prefix.is_empty() {
            self.leaf_names.insert(name.to_owned());
        }
    }

    fn collect(
        &mut self,
        items: impl Iterator<Item = ast::Item>,
        prefix: &str,
        owner: &Path,
        source: &str,
    ) {
        for item in items {
            match item {
                ast::Item::Fn(function) => {
                    if let Some(name) = function.name() {
                        self.insert_function(prefix, name.text().as_ref());
                    }
                }
                ast::Item::MacroCall(call)
                    if call.path().is_some_and(|path| {
                        matches!(
                            path.syntax().text().to_string().as_str(),
                            "proptest" | "proptest::proptest" | "::proptest::proptest"
                        )
                    }) =>
                {
                    let starts = crate::test_oracle_line_starts(source);
                    for test in crate::test_oracle_tests_in_macro_tree(source, &starts, &call) {
                        self.insert_function(prefix, &test.name);
                    }
                }
                ast::Item::Module(module) => {
                    let Some(name) = module.name() else { continue };
                    let name = name.text().to_string();
                    if let Some(inline) = module.item_list() {
                        self.collect(inline.items(), &format!("{prefix}{name}::"), owner, source);
                    } else if prefix.is_empty() {
                        let child = if let Some(relative) =
                            crate::rust_region_scan::module_path_attribute(&module)
                        {
                            let relative = Path::new(&relative);
                            relative
                                .components()
                                .all(|part| {
                                    matches!(
                                        part,
                                        std::path::Component::Normal(_)
                                            | std::path::Component::CurDir
                                    )
                                })
                                .then(|| owner.with_file_name(relative))
                        } else if name == "tests" {
                            crate::cache_payload_tamper_recovery::owner_local_tests_path(owner)
                        } else {
                            None
                        };
                        if let Some(child) = child {
                            self.modules.insert(name, child);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}
