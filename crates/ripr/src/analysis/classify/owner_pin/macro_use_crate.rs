//! #23184: what `#[macro_use] extern crate NAME;` of a package in this
//! repository may bring in.
//!
//! The import takes every macro in the root of the crate, so it replaces a
//! standard assertion only when that root holds a macro of the same name. A
//! macro gets there by `#[macro_export]`, by an import or glob, a private one
//! in the root included, or by an expansion that writes one of those. ripr
//! reads the package's own files for all of them; a run on the importing
//! package alone does not index them.

use super::super::call_identity::has_path_attribute;
use super::unseen_member::sources_below;
use super::{MacroBindingKind, RustIndex, assertion_context_macros, whole_word_offsets};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::syntax::{parse_clean_source_file, trusted_macro_binding_sites};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasAttrs, HasName, HasVisibility},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

/// Macros of the standard library that expand to no item another crate could
/// see. A package's own macro of the same name is read instead.
const STANDARD_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "cfg",
    "column",
    "compile_error",
    "concat",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "env",
    "file",
    "format",
    "format_args",
    "global_asm",
    "include_bytes",
    "include_str",
    "line",
    "matches",
    "module_path",
    "option_env",
    "panic",
    "stringify",
    "thread_local",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

/// `(crate, macro)`: registry macros used as an item whose expansion holds
/// the items of their arguments and nothing with a macro in it.
const PLAIN_ITEM_MACROS: &[(&str, &str)] = &[
    ("bitflags", "bitflags"),
    ("cfg_if", "cfg_if"),
    ("lazy_static", "lazy_static"),
    ("pin_project_lite", "pin_project"),
];

/// [`macro_use_names`], read once per index.
pub(super) fn names_from(
    index: &RustIndex,
    library: &Path,
    relative: &Path,
) -> Option<Arc<BTreeSet<String>>> {
    let memo = &index.call_identity_memos.macro_use_names;
    if let Some(known) = memo.borrow().get(library) {
        return known.clone();
    }
    let names = macro_use_names(index, library, relative).map(Arc::new);
    memo.borrow_mut()
        .insert(library.to_path_buf(), names.clone());
    names
}

/// The audited macro names the library at `root_file` may hand to a
/// `#[macro_use] extern crate`, or `None` when its files leave that open.
/// `relative` is the same file below the workspace root.
fn macro_use_names(
    index: &RustIndex,
    root_file: &Path,
    relative: &Path,
) -> Option<BTreeSet<String>> {
    let directory = root_file.parent()?;
    let sources: Vec<(Vec<String>, String)> = sources_below(directory)?
        .into_iter()
        .map(|(path, source)| Some((module_of(directory, root_file, &path)?, source)))
        .collect::<Option<_>>()?;
    // Without its root file, no import would count as one of the root.
    if sources.iter().all(|(module, _)| !module.is_empty()) {
        return None;
    }
    names_of(&sources, &|krate| {
        index.drop_in_manifests.verified_root(relative, krate)
    })
}

/// The module path that the place of `path` gives it.
fn module_of(directory: &Path, root_file: &Path, path: &Path) -> Option<Vec<String>> {
    if path == root_file {
        return Some(Vec::new());
    }
    let mut segments: Vec<String> = path
        .strip_prefix(directory)
        .ok()?
        .with_extension("")
        .iter()
        .map(|part| part.to_str().map(str::to_string))
        .collect::<Option<_>>()?;
    if segments.last().is_some_and(|last| last == "mod") {
        segments.pop();
    }
    Some(segments)
}

/// What the files of one library declare, by module path.
#[derive(Default)]
struct Library {
    /// Every module and enum declared without a `cfg`.
    scopes: BTreeSet<Vec<String>>,
    /// Names an `extern crate` binds anywhere.
    crates: BTreeSet<String>,
    /// The bodies of each `macro_rules!`.
    macros: BTreeMap<String, Vec<String>>,
    /// Some `#[macro_use] extern crate` brings macros nobody names.
    takes_macros: bool,
}

/// One leaf of a `use` item: its path, and the name it binds or `*`.
struct Leaf {
    module: Vec<String>,
    path: Vec<String>,
    binds: String,
    /// Its item has a visibility, so a glob of `module` carries it on.
    has_visibility: bool,
}

/// One macro called where an item stands.
struct ItemCall {
    module: Vec<String>,
    path: Vec<String>,
}

fn names_of(
    sources: &[(Vec<String>, String)],
    registry: &dyn Fn(&str) -> bool,
) -> Option<BTreeSet<String>> {
    let audited = assertion_context_macros();
    let mut library = Library::default();
    let mut leaves = Vec::new();
    let mut calls = Vec::new();
    let mut tokens = Vec::new();
    let mut exported = BTreeSet::new();
    for (module, source) in sources {
        // A `#[path]` may load a file of another directory.
        if has_path_attribute(source) || is_proc_macro_source(source) {
            return None;
        }
        // Every `mod name;` of the package is one of the files read here.
        for (name, site) in
            trusted_macro_binding_sites(source, &BTreeSet::new(), &audited, &|_, _| true, &|_| {
                false
            })
        {
            let stays_inside = match site.kind {
                MacroBindingKind::Definition
                | MacroBindingKind::Import
                | MacroBindingKind::UnverifiedDropIn(_)
                | MacroBindingKind::ForeignGlob(_) => site.crate_local,
                // What this crate imports the same way is not in its root.
                MacroBindingKind::MacroUse(_) | MacroBindingKind::ExternMacroUse { .. } => true,
                MacroBindingKind::Unparsed | MacroBindingKind::Included => return None,
                _ => false,
            };
            if !stays_inside {
                exported.insert(name);
            }
        }
        let parse = parse_clean_source_file(source)?;
        for node in parse.tree().syntax().descendants() {
            read_node(
                &node,
                module,
                &mut library,
                &mut leaves,
                &mut calls,
                &mut tokens,
            )?;
        }
    }
    // Only the root, and the modules whose items a glob carries there, matter.
    let mut open = vec![Vec::new()];
    let mut read = BTreeSet::new();
    while let Some(module) = open.pop() {
        for leaf in leaves
            .iter()
            .filter(|leaf| leaf.module == module && (module.is_empty() || leaf.has_visibility))
        {
            if leaf.binds == "*" {
                // A glob of another crate may hand on a macro of any name.
                open.extend(library.glob_target(&leaf.module, &leaf.path)?);
            } else if audited.contains(&leaf.binds.as_str()) && !library.is_standard(leaf) {
                exported.insert(leaf.binds.clone());
            }
        }
        read.insert(module);
        open.retain(|module| !read.contains(module));
    }
    for text in &tokens {
        exported.extend(token_imports(text, &library, &audited)?);
    }
    library
        .item_calls_stay_plain(calls, &leaves, registry)
        .then_some(exported)
}

/// Records what one syntax node adds. `None` for an item ripr cannot place.
fn read_node(
    node: &SyntaxNode,
    file: &[String],
    library: &mut Library,
    leaves: &mut Vec<Leaf>,
    calls: &mut Vec<ItemCall>,
    tokens: &mut Vec<String>,
) -> Option<()> {
    if let Some(item) = ast::Module::cast(node.clone()) {
        declare(node, file, item.name(), &item, library);
    } else if let Some(item) = ast::Enum::cast(node.clone()) {
        declare(node, file, item.name(), &item, library);
    } else if let Some(item) = ast::ExternCrate::cast(node.clone()) {
        let name = item
            .rename()
            .and_then(|rename| rename.name())
            .map(|name| name.text().to_string())
            .or_else(|| item.name_ref().map(|name| name.text().to_string()))?;
        library.crates.insert(plain_name(&name));
        library.takes_macros |= item
            .attrs()
            .any(|attr| attr.syntax().text().to_string().contains("macro_use"));
    } else if let Some(item) = ast::Use::cast(node.clone()) {
        if let Some(module) = module_scope(node, file) {
            read_leaves(&item, &module, leaves);
        }
    } else if let Some(item) = ast::MacroRules::cast(node.clone()) {
        let name = plain_name(&item.name()?.text());
        let body = mask_comments_and_strings(&item.token_tree()?.syntax().to_string());
        library.macros.entry(name).or_default().push(body);
    } else if let Some(call) = ast::MacroCall::cast(node.clone()) {
        let is_item = node.parent().is_some_and(|parent| {
            matches!(
                parent.kind(),
                SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST
            )
        });
        if is_item {
            calls.push(ItemCall {
                module: module_scope(node, file).unwrap_or_else(|| file.to_vec()),
                path: segments(&call.path()?.syntax().to_string()),
            });
            // A macro may place the calls in its arguments as items too.
            let arguments = mask_comments_and_strings(&call.token_tree()?.syntax().to_string());
            calls.extend(calls_in(&arguments)?.into_iter().map(|path| ItemCall {
                module: file.to_vec(),
                path,
            }));
        }
    } else if ast::TokenTree::can_cast(node.kind())
        && node.parent().is_some_and(|parent| {
            !ast::TokenTree::can_cast(parent.kind()) && !ast::Meta::can_cast(parent.kind())
        })
    {
        tokens.push(mask_comments_and_strings(&node.to_string()));
    }
    Some(())
}

/// Records a module or enum that every build of the crate has.
fn declare(
    node: &SyntaxNode,
    file: &[String],
    name: Option<ast::Name>,
    item: &impl HasAttrs,
    library: &mut Library,
) {
    let conditional = item
        .attrs()
        .any(|attr| attr.syntax().text().to_string().contains("cfg"));
    if let (false, Some(name), Some(mut path)) = (conditional, name, module_scope(node, file)) {
        path.push(plain_name(&name.text()));
        library.scopes.insert(path);
    }
}

/// The module that holds the item `node`, or `None` for an item of a block.
fn module_scope(node: &SyntaxNode, file: &[String]) -> Option<Vec<String>> {
    let mut inner = Vec::new();
    for ancestor in node.ancestors().skip(1) {
        if ast::BlockExpr::can_cast(ancestor.kind()) {
            return None;
        }
        if let Some(module) = ast::Module::cast(ancestor) {
            inner.push(plain_name(&module.name()?.text()));
        }
    }
    inner.reverse();
    Some(file.iter().cloned().chain(inner).collect())
}

fn read_leaves(item: &ast::Use, module: &[String], leaves: &mut Vec<Leaf>) {
    for tree in item
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|tree| tree.use_tree_list().is_none())
    {
        let mut parts: Vec<String> = tree
            .syntax()
            .ancestors()
            .filter_map(ast::UseTree::cast)
            .filter_map(|tree| tree.path())
            .map(|path| path.syntax().to_string())
            .collect();
        parts.reverse();
        let path = segments(&parts.join("::"));
        let binds = if tree.star_token().is_some() {
            "*".to_string()
        } else {
            tree.rename()
                .map(|rename| {
                    rename
                        .name()
                        .map_or_else(|| "_".to_string(), |name| plain_name(&name.text()))
                })
                .or_else(|| path.last().cloned())
                .unwrap_or_default()
        };
        leaves.push(Leaf {
            module: module.to_vec(),
            path,
            binds,
            has_visibility: item.visibility().is_some(),
        });
    }
}

fn plain_name(name: &str) -> String {
    name.trim_start_matches("r#").to_string()
}

/// The segments of a path, with an empty first one for a leading `::`.
fn segments(path: &str) -> Vec<String> {
    path.split("::")
        .map(|segment| plain_name(segment.trim()))
        .collect()
}

impl Library {
    /// The module or enum of this package that `path`, read in `module`,
    /// leads to by declarations alone. `Some(None)` is a path of the standard
    /// library, `None` any other.
    fn glob_target(&self, module: &[String], path: &[String]) -> Option<Option<Vec<String>>> {
        let mut at = module.to_vec();
        let mut steps = path.iter().peekable();
        match steps.peek().map(|step| step.as_str()) {
            Some("crate" | "$crate") => {
                at.clear();
                steps.next();
            }
            Some("self" | "super") => {
                while let Some(step) =
                    steps.next_if(|step| matches!(step.as_str(), "self" | "super"))
                {
                    if step == "super" {
                        at.pop()?;
                    }
                }
            }
            // The name may be another crate's or the root's (edition 2015).
            Some(first) if self.crates.contains(first) => return None,
            Some(first @ ("std" | "core" | "alloc")) => {
                return (!self.declares(first)).then_some(None);
            }
            _ => {}
        }
        for step in steps {
            at.push(step.clone());
            if !self.scopes.contains(&at) {
                return None;
            }
        }
        Some(Some(at))
    }

    fn holds(&self, module: &[String], path: &[String]) -> bool {
        self.glob_target(module, path).is_some()
    }

    fn declares(&self, name: &str) -> bool {
        self.crates.contains(name)
            || self
                .scopes
                .iter()
                .any(|scope| scope.last().is_some_and(|last| last == name))
    }

    /// Whether `leaf` imports the standard macro of the name it binds.
    fn is_standard(&self, leaf: &Leaf) -> bool {
        matches!(leaf.path.as_slice(), [root, name]
            if *name == leaf.binds && matches!(root.as_str(), "std" | "core") && !self.declares(root))
    }

    /// Whether no macro called as an item, nor one those call, may write an
    /// export that the package's own files do not spell.
    fn item_calls_stay_plain(
        &self,
        calls: Vec<ItemCall>,
        leaves: &[Leaf],
        registry: &dyn Fn(&str) -> bool,
    ) -> bool {
        let mut open = calls;
        let mut read = BTreeSet::new();
        while let Some(call) = open.pop() {
            let Some(name) = call.path.last() else {
                return false;
            };
            let imported = (call.path.len() == 1)
                .then(|| leaves.iter().filter(|leaf| leaf.binds == *name))
                .into_iter()
                .flatten()
                .map(|leaf| leaf.path.as_slice());
            let mut paths: Vec<&[String]> = imported.collect();
            if paths.is_empty() {
                paths.push(&call.path);
            }
            for path in paths {
                let Some(target) = path.last() else {
                    return false;
                };
                if self.is_plain_registry_macro(path, registry) {
                    continue;
                }
                let own_path = path.len() == 1
                    || matches!(path[0].as_str(), "crate" | "$crate" | "self" | "super");
                let standard = STANDARD_MACROS.contains(&target.as_str())
                    && (path.len() == 1
                        || (path.len() == 2
                            && matches!(path[0].as_str(), "std" | "core")
                            && !self.declares(&path[0])));
                match self.macros.get(target) {
                    Some(bodies) if own_path => {
                        // Another crate's macro of this name may be meant.
                        if path.len() == 1
                            && (self.takes_macros || self.foreign_glob(leaves, &call.module))
                        {
                            return false;
                        }
                        if read.insert(target.clone()) {
                            for body in bodies {
                                let Some(inner) = calls_in(body) else {
                                    return false;
                                };
                                open.extend(inner.into_iter().map(|path| ItemCall {
                                    module: call.module.clone(),
                                    path,
                                }));
                            }
                        }
                    }
                    _ if standard
                        && !(path.len() == 1
                            && (self.takes_macros || self.foreign_glob(leaves, &call.module))) => {}
                    _ => return false,
                }
            }
        }
        true
    }

    /// Whether `module` or one around it imports a glob of another crate.
    fn foreign_glob(&self, leaves: &[Leaf], module: &[String]) -> bool {
        leaves.iter().any(|leaf| {
            leaf.binds == "*"
                && module.starts_with(&leaf.module)
                && !self.holds(&leaf.module, &leaf.path)
        })
    }

    fn is_plain_registry_macro(&self, path: &[String], registry: &dyn Fn(&str) -> bool) -> bool {
        matches!(path, [krate, name]
            if PLAIN_ITEM_MACROS.contains(&(krate.as_str(), name.as_str()))
                && !self.declares(krate)
                && registry(krate))
    }
}

/// The paths of the macros that masked macro tokens call, or `None` when a
/// fragment names one.
fn calls_in(tokens: &str) -> Option<Vec<Vec<String>>> {
    let mut calls = Vec::new();
    for (at, _) in tokens.match_indices('!') {
        let after = tokens[at + 1..].trim_start();
        if !after.starts_with(['(', '[', '{', '$']) && !starts_with_name(after) {
            continue;
        }
        let before = tokens[..at].trim_end();
        let start = before
            .char_indices()
            .rev()
            .take_while(|(_, ch)| ch.is_alphanumeric() || matches!(ch, '_' | ':' | '#' | '$'))
            .last()
            .map_or(before.len(), |(at, _)| at);
        // `mid :: name!` and `$($step)::+!` spell a path this does not read.
        let operand = before.trim_end_matches(['+', '*', '?', ':', ' ']);
        if before[..start].trim_end().ends_with("::")
            || (operand.ends_with(')') && after.starts_with(['(', '[', '{']))
        {
            return None;
        }
        let path = before[start..].trim_start_matches(':');
        // An operator, a pattern, or the `#` of an inner attribute.
        if path.is_empty() || path == "#" || path == "macro_rules" {
            continue;
        }
        let path = segments(path);
        if path
            .iter()
            .any(|step| step.contains('$') && step != "$crate")
        {
            return None;
        }
        // `r#try!`, `if !x`: only the first is a name before the `!`.
        if path.last().is_some_and(|name| starts_with_name(name)) {
            calls.push(path);
        }
    }
    Some(calls)
}

fn starts_with_name(text: &str) -> bool {
    text.starts_with(|ch: char| ch.is_alphabetic() || ch == '_')
}

/// The audited names that an import written in masked macro tokens may bind,
/// or `None` when such an import may take a whole foreign module.
fn token_imports(tokens: &str, library: &Library, audited: &[&str]) -> Option<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for at in whole_word_offsets(tokens, "use") {
        let rest = &tokens[at + "use".len()..];
        let import = rest.split(';').next().unwrap_or(rest);
        let path: String = import.split_whitespace().collect();
        if path.replace("$crate", "").contains('$') {
            return None;
        }
        if let Some((module, _)) = path.split_once('*') {
            let module = segments(module.strip_suffix("::")?);
            // Where the import lands is open, so only a path from the root,
            // or one that leaves no module of this crate, is read.
            let climbs = module.iter().all(|step| step == "super" || step == "self");
            let rooted = matches!(module.first()?.as_str(), "crate" | "$crate");
            if !climbs && !(rooted && library.holds(&[], &module)) {
                return None;
            }
        }
        names.extend(
            audited
                .iter()
                .filter(|name| !whole_word_offsets(import, name).is_empty())
                .map(ToString::to_string),
        );
    }
    Some(names)
}

/// Whether `source` exports a procedural macro, which no `macro_rules!` shows.
fn is_proc_macro_source(source: &str) -> bool {
    let compact: String = mask_comments_and_strings(source)
        .split_whitespace()
        .collect();
    compact.contains("#[proc_macro")
}

#[cfg(test)]
mod tests;
