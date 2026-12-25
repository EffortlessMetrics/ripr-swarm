//! Resolve authored Rust test references once per source file. Keep only declaration
//! names and explicit module paths; test execution and oracle strength are separate.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ra_ap_syntax::ast::{self, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxKind};

/// References that were already unresolved when the check began (#16784), one
/// per line. Such a reference stays an advisory; any other fails the gate.
pub(super) const KNOWN_UNRESOLVED_PATH: &str = "policy/traceability-unresolved-tests.txt";

/// The known list, or an empty one when the file is absent.
pub(super) fn known_unresolved() -> Result<BTreeSet<String>, String> {
    let path = Path::new(KNOWN_UNRESOLVED_PATH);
    if !path.exists() {
        return Ok(BTreeSet::new());
    }
    let text = std::fs::read_to_string(path)
        .map_err(|err| format!("read {KNOWN_UNRESOLVED_PATH}: {err}"))?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect())
}

#[derive(Default)]
pub(super) struct TestSymbols {
    files: BTreeMap<PathBuf, Declarations>,
    /// Every unresolved Rust test reference seen, as `<file>::<symbol>`.
    unresolved: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Default)]
struct Declarations {
    /// Functions and inline modules, by their path inside the file.
    names: BTreeSet<String>,
    leaf_names: BTreeSet<String>,
    // Top-level, out-of-line modules named by an owner-local reference (#16694).
    modules: BTreeMap<String, Vec<PathBuf>>,
}

impl TestSymbols {
    pub(super) fn record_unresolved(&mut self, reference: &str, id: &str) {
        self.unresolved
            .entry(reference.to_owned())
            .or_default()
            .insert(id.to_owned());
    }

    /// Split what was recorded into new failures and known advisories. A known
    /// row that no longer matches an unresolved reference is an advisory too:
    /// failing on it would eject an unrelated queued PR whenever another one
    /// repairs a reference.
    pub(super) fn judge(
        &self,
        known: &BTreeSet<String>,
        violations: &mut Vec<String>,
        advisories: &mut Vec<String>,
    ) {
        for (reference, ids) in &self.unresolved {
            let ids = ids.iter().cloned().collect::<Vec<_>>().join(", ");
            let message = format!(
                "{ids} `tests` reference has no matching Rust function declaration: {reference}"
            );
            if known.contains(reference) {
                advisories.push(format!("{message} (listed in {KNOWN_UNRESOLVED_PATH})"));
            } else {
                violations.push(message);
            }
        }
        for reference in known {
            if !self.unresolved.contains_key(reference) {
                advisories.push(format!(
                    "{KNOWN_UNRESOLVED_PATH} lists a reference that is no longer unresolved; \
                     remove the line: {reference}"
                ));
            }
        }
    }

    fn declarations(&mut self, path: &Path) -> Result<&Declarations, String> {
        match self.files.entry(path.to_owned()) {
            std::collections::btree_map::Entry::Occupied(entry) => Ok(entry.into_mut()),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let source = std::fs::read_to_string(path)
                    .map_err(|err| format!("read {}: {err}", path.display()))?;
                let tree = SourceFile::parse(&source, Edition::CURRENT).tree();
                let mut declarations = Declarations::default();
                declarations.collect(tree.items(), "", path);
                Ok(entry.insert(declarations))
            }
        }
    }

    /// Whether `suffix` names a declaration in `path`: a function or inline
    /// module there, a function in one of its out-of-line modules, or a bare
    /// function name that moved to the file's own `tests` module (#16694).
    pub(super) fn contains(&mut self, path: &Path, suffix: &str) -> Result<bool, String> {
        // `foo/tests.rs::tests::case` repeats the module the file already is.
        let suffix = if path.file_name().is_some_and(|name| name == "tests.rs") {
            suffix.strip_prefix("tests::").unwrap_or(suffix)
        } else {
            suffix
        };
        let declarations = self.declarations(path)?;
        if declarations.names.contains(suffix)
            || declarations.leaf_names.contains(suffix)
            || declarations.modules.contains_key(suffix)
        {
            return Ok(true);
        }
        let (module, name) = suffix.split_once("::").unwrap_or(("tests", suffix));
        if name.is_empty() || name.contains("::") {
            return Ok(false);
        }
        let Some(children) = declarations.modules.get(module).cloned() else {
            return Ok(false);
        };
        for child in children {
            if child.is_file() && self.declarations(&child)?.names.contains(name) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Declarations {
    fn insert_function(&mut self, prefix: &str, name: &str) {
        self.names.insert(format!("{prefix}{name}"));
        if !prefix.is_empty() {
            self.leaf_names.insert(name.to_owned());
        }
    }

    fn collect(&mut self, items: impl Iterator<Item = ast::Item>, prefix: &str, owner: &Path) {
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
                    if let Some(tree) = call.token_tree() {
                        // Property signatures are direct tokens. Their argument lists,
                        // bodies and the configuration attribute are nested token trees.
                        let mut tokens = tree
                            .syntax()
                            .children_with_tokens()
                            .filter(|element| !element.kind().is_trivia());
                        while let Some(element) = tokens.next() {
                            if element.kind() == SyntaxKind::FN_KW
                                && let Some(name) = tokens.next().and_then(|next| next.into_token())
                                && name.kind() == SyntaxKind::IDENT
                            {
                                self.insert_function(prefix, name.text());
                            }
                        }
                    }
                }
                ast::Item::Module(module) => {
                    let Some(name) = module.name() else { continue };
                    let name = name.text().to_string();
                    if let Some(inline) = module.item_list() {
                        self.names.insert(format!("{prefix}{name}"));
                        self.collect(inline.items(), &format!("{prefix}{name}::"), owner);
                    } else if prefix.is_empty() {
                        let child = if let Some(relative) =
                            crate::rust_region_scan::module_path_attribute(&module)
                        {
                            path_inside_checkout(owner, Path::new(&relative))
                        } else if name == "tests" {
                            crate::cache_payload_tamper_recovery::owner_local_tests_path(owner)
                        } else {
                            None
                        };
                        if let Some(child) = child {
                            self.modules.entry(name).or_default().push(child);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// `relative` as `#[path]` resolves it beside the file `owner`. Both are
/// relative to the checkout, so a path that climbs above its start, or is not
/// relative at all, is outside it and is not read.
fn path_inside_checkout(owner: &Path, relative: &Path) -> Option<PathBuf> {
    use std::path::Component;

    let mut resolved = PathBuf::new();
    for part in owner.parent()?.components().chain(relative.components()) {
        match part {
            Component::Normal(name) => resolved.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                if !resolved.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(resolved)
}
