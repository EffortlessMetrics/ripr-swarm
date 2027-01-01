//! #21514: an item beside a glob import that the scope table does not
//! show, written by an `include!` or by a local `macro_rules!` call.
//!
//! `use fx::*;` hands the test the library's function only while nothing
//! in the module declares the name. The reading here only withholds, and
//! only when this workspace's source spells the other item: a pasted file
//! or a one-arm macro expansion that parses as plain items and declares a
//! value of the owner's name at its top level. Whatever it cannot read (a
//! computed path, metavariables, several arms or definitions, another
//! crate's macro, anything under `cfg`) is left as it was read before.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ra_ap_syntax::ast::{self, HasAttrs, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode};

use super::unseen_rebinding::{ancestry, gated, macro_use_mount_offset, module_items};
use super::{
    OwnerPinSyntax, RustIndex, flattened_use_paths, mask_comments_and_strings, strip_raw,
    unindexed_fragment, whole_word_offsets,
};
use crate::analysis::facts::repository_relative_target;
use crate::analysis::syntax::parse_clean_source_file;

/// How many pastes and expansions one reading follows.
const MAX_HOPS: usize = 8;

/// How many pasted files are searched for macro definitions per file.
const MAX_PASTED_FILES: usize = 64;

/// Every `macro_rules!` of the indexed files by name and by each file it
/// is written in or below: where it is and, when it sits at module level
/// under no `cfg` and has one arm, the text inside that arm's expansion.
pub(super) type MacroTable = BTreeMap<String, BTreeMap<PathBuf, Vec<Definition>>>;

/// One `macro_rules!` definition.
#[derive(Clone, Debug)]
pub(super) struct Definition {
    file: PathBuf,
    /// Where it starts in its file.
    offset: u32,
    /// Whether it sits among the file's own items.
    top_level: bool,
    /// The text inside its one arm's expansion.
    expansion: Option<Arc<str>>,
}

/// A macro's expansion and the offset in the calling file from which it is
/// in textual scope.
type LocalMacro = (Arc<str>, u32);

/// The names one file may give to another macro.
#[derive(Debug, Default)]
pub(super) struct MacroRebinds {
    /// Last segments and aliases of its imports.
    imported: BTreeSet<String>,
    modules: BTreeSet<String>,
    /// Whether any name may be taken (`#[macro_use] extern crate`).
    any: bool,
}

/// Verdicts per (file, module stack, owner name).
pub(super) type GlobTwinMemo = BTreeMap<(PathBuf, Vec<String>, String), bool>;

/// Whether an item-position `include!` or local macro call in module
/// `stack` of `file` writes a value named `name` beside the module's
/// imports.
pub(super) fn scope_writes_twin(
    index: &RustIndex,
    syntax: &OwnerPinSyntax,
    file: &Path,
    stack: &[String],
    name: &str,
) -> bool {
    let name = strip_raw(name);
    let key = (file.to_path_buf(), stack.to_vec(), name.to_string());
    if let Some(known) = syntax.glob_twin_memo.borrow().get(&key) {
        return *known;
    }
    let reading = Reading {
        index,
        syntax,
        crate_file: file,
        name,
        call_offset: Cell::new(0),
        scope_read: Cell::new(false),
        local_macros: RefCell::default(),
    };
    let verdict = reading.items_write_twin(&module_items(index, file, stack), file, 0, false);
    syntax.glob_twin_memo.borrow_mut().insert(key, verdict);
    verdict
}

struct Reading<'a> {
    index: &'a RustIndex,
    syntax: &'a OwnerPinSyntax,
    /// A file of the crate whose macros are in reach.
    crate_file: &'a Path,
    name: &'a str,
    /// Where the module's own call under reading starts.
    call_offset: Cell<u32>,
    /// Whether the reading asked what is in scope at that call.
    scope_read: Cell<bool>,
    /// [`Reading::local_macro`] answers.
    local_macros: RefCell<BTreeMap<String, Option<LocalMacro>>>,
}

impl Reading<'_> {
    /// Whether `items`, written in or pasted into `origin`, declare the
    /// name or call something that does. `declared` is false for the
    /// module's own items, which the scope table already reads.
    fn items_write_twin(
        &self,
        items: &[ast::Item],
        origin: &Path,
        hops: usize,
        declared: bool,
    ) -> bool {
        items.iter().any(|item| match item {
            ast::Item::MacroCall(call) if !gated(call, true) => {
                self.call_writes_twin(call, origin, hops)
            }
            ast::Item::Static(item) if declared => !gated(item, true) && self.takes_name(item),
            ast::Item::Const(item) if declared => !gated(item, true) && self.takes_name(item),
            ast::Item::Fn(item) if declared => !gated(item, true) && self.takes_name(item),
            ast::Item::Struct(item) if declared => {
                !gated(item, true)
                    && self.takes_name(item)
                    && !matches!(item.field_list(), Some(ast::FieldList::RecordFieldList(_)))
            }
            _ => false,
        })
    }

    /// Whether `item` declares the name for something else. An item whose
    /// own text spells the name again (`fn scale(n: u32) -> u32 {
    /// fx::scale(n) }`, `{ use fx::{scale as real}; real(n) }`) may hand
    /// the call on to the function, so it does not count.
    fn takes_name(&self, item: &impl HasName) -> bool {
        item.name()
            .is_some_and(|name| strip_raw(name.text()) == self.name)
            && whole_word_offsets(
                &mask_comments_and_strings(&item.syntax().text().to_string()),
                self.name,
            )
            .len()
                == 1
    }

    fn call_writes_twin(&self, call: &ast::MacroCall, origin: &Path, hops: usize) -> bool {
        if hops >= MAX_HOPS {
            return false;
        }
        if hops == 0 {
            self.call_offset
                .set(call.syntax().text_range().start().into());
        }
        let Some(called) = call.path().map(|path| {
            path.syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect::<String>()
                .replace("r#", "")
        }) else {
            return false;
        };
        let Some(arguments) = call.token_tree() else {
            return false;
        };
        if matches!(
            called.as_str(),
            "include" | "std::include" | "core::include" | "::std::include" | "::core::include"
        ) {
            // An import, a module or another crate's macros may give the
            // name to something else in the file that writes the call.
            if self.file_may_rebind_macro(origin, &called) {
                return false;
            }
            // A local `include` macro would take the bare name, in this
            // crate or in another that pastes the same file.
            if called == "include" && self.macro_table().contains_key("include") {
                return false;
            }
            return sole_string_literal(&arguments)
                .and_then(|literal| repository_relative_target(origin, Path::new(&literal)))
                .is_some_and(|target| {
                    // One reading per pasted file and depth, however many
                    // modules paste it: a deeper paste may stop short.
                    let key = (
                        target.clone(),
                        vec![String::from("include!"), hops.to_string()],
                        self.name.to_string(),
                    );
                    if let Some(known) = self.syntax.glob_twin_memo.borrow().get(&key) {
                        return *known;
                    }
                    let asked = self.scope_read.replace(false);
                    let verdict = self.pasted_file_writes_twin(&target, hops).unwrap_or(false);
                    // A paste that calls a macro reads by where it is
                    // pasted.
                    if !self.scope_read.get() {
                        self.syntax.glob_twin_memo.borrow_mut().insert(key, verdict);
                    }
                    self.scope_read.set(asked || self.scope_read.get());
                    verdict
                });
        }
        self.macro_call_writes_twin(&called, origin, hops)
    }

    fn pasted_file_writes_twin(&self, target: &Path, hops: usize) -> Option<bool> {
        let parse = parse_clean_source_file(&fragment_source(self.index, target)?)?;
        let items: Vec<ast::Item> = parse.tree().items().collect();
        Some(self.items_write_twin(&items, target, hops + 1, true))
    }

    fn macro_call_writes_twin(&self, called: &str, origin: &Path, hops: usize) -> bool {
        if called.contains("::") {
            return false;
        }
        self.scope_read.set(true);
        let Some((expansion, reaches_from)) = self.local_macro(called) else {
            return false;
        };
        if reaches_from > self.call_offset.get() || self.file_may_rebind_macro(origin, called) {
            return false;
        }
        let Some(parse) = parse_clean_source_file(&expansion) else {
            return false;
        };
        let items: Vec<ast::Item> = parse.tree().items().collect();
        // A paste the expansion writes starts from the caller's file.
        self.items_write_twin(&items, origin, hops + 1, true)
    }

    /// The expansion of the one definition of `called` in the calling file
    /// and the files below it, and the offset in the calling file from which it is shown to be in
    /// textual scope: after it in the same file, or after a
    /// `#[macro_use] mod` that mounts its file. Kept per name, since a
    /// file may call one macro thousands of times.
    fn local_macro(&self, called: &str) -> Option<LocalMacro> {
        if let Some(known) = self.local_macros.borrow().get(called) {
            return known.clone();
        }
        let found = self.find_local_macro(called);
        self.local_macros
            .borrow_mut()
            .insert(called.to_string(), found.clone());
        found
    }

    fn find_local_macro(&self, called: &str) -> Option<LocalMacro> {
        let below = self.macro_table().get(called)?.get(self.crate_file)?;
        let [definition] = below.as_slice() else {
            return None;
        };
        let expansion = definition.expansion.as_ref()?;
        if !definition.top_level {
            return None;
        }
        let reaches_from = if definition.file == self.crate_file {
            definition.offset
        } else {
            macro_use_mount_offset(self.index, self.syntax, &definition.file, self.crate_file)?
        };
        Some((Arc::clone(expansion), reaches_from))
    }

    /// Whether `file` spells something that may take the macro name
    /// `called` from the builtin or from the crate's own definition: an
    /// import or alias of its last segment, a module, import or crate alias
    /// named like its first, or `#[macro_use] extern crate`. A file that cannot be read
    /// may take any name.
    fn file_may_rebind_macro(&self, file: &Path, called: &str) -> bool {
        let known = self.syntax.macro_rebinds.borrow().get(file).cloned();
        let rebinds = known.unwrap_or_else(|| {
            let rebinds = Arc::new(macro_rebinds(self.index, file));
            self.syntax
                .macro_rebinds
                .borrow_mut()
                .insert(file.to_path_buf(), Arc::clone(&rebinds));
            rebinds
        });
        let last = called.rsplit("::").next().unwrap_or(called);
        let first = called
            .trim_start_matches("::")
            .split("::")
            .next()
            .filter(|_| called.contains("::"));
        rebinds.any
            || rebinds.imported.contains(last)
            || first.is_some_and(|first| {
                rebinds.modules.contains(first) || rebinds.imported.contains(first)
            })
    }

    fn macro_table(&self) -> &MacroTable {
        self.syntax
            .macro_table
            .get_or_init(|| macro_table(self.index, self.syntax))
    }
}

/// What `file` spells that may take a macro name.
fn macro_rebinds(index: &RustIndex, file: &Path) -> MacroRebinds {
    let mut rebinds = MacroRebinds::default();
    let tree = if index.files().get(file).is_some() {
        index
            .source_syntax
            .get(index, file)
            .and_then(|syntax| syntax.tree())
    } else {
        fragment_source(index, file)
            .and_then(|source| parse_clean_source_file(&source))
            .map(|parse| parse.tree())
    };
    let Some(tree) = tree else {
        rebinds.any = true;
        return rebinds;
    };
    for node in tree.syntax().descendants() {
        if let Some(item) = ast::Use::cast(node.clone()) {
            for use_path in flattened_use_paths(&item.syntax().text().to_string()) {
                let name = use_path
                    .alias
                    .as_deref()
                    .or_else(|| use_path.path.rsplit("::").next());
                rebinds
                    .imported
                    .extend(name.map(|name| strip_raw(name).to_string()));
            }
        } else if let Some(module) = ast::Module::cast(node.clone()) {
            rebinds
                .modules
                .extend(module.name().map(|name| strip_raw(name.text()).to_string()));
        } else if let Some(item) = ast::ExternCrate::cast(node) {
            rebinds.any |= item.syntax().text().to_string().contains("macro_use");
            rebinds.imported.extend(
                item.rename()
                    .and_then(|rename| rename.name())
                    .map(|name| strip_raw(name.text()).to_string()),
            );
        }
    }
    rebinds
}

fn macro_table(index: &RustIndex, syntax: &OwnerPinSyntax) -> MacroTable {
    let mut table = MacroTable::new();
    for (path, facts) in index.files().iter() {
        let source = &facts.data().source;
        let defines = source.contains("macro_rules");
        if !defines && !source.contains("include") {
            continue;
        }
        let Some(tree) = index
            .source_syntax
            .get(index, path)
            .and_then(|syntax| syntax.tree())
        else {
            continue;
        };
        // An inner `cfg` may drop the whole file.
        let file_dropped = tree
            .attrs()
            .any(|attr| attr.syntax().text().to_string().contains("cfg"));
        // Definitions the items do not show: inside another macro's
        // arguments or expansion, or in a file pasted here.
        let mut unread = if defines {
            spelled_macro_names(source)
        } else {
            Vec::new()
        };
        let mut found = Vec::new();
        for rules in tree
            .syntax()
            .descendants()
            .filter_map(ast::MacroRules::cast)
        {
            let Some(name) = rules.name() else {
                continue;
            };
            let name = strip_raw(name.text()).to_string();
            if let Some(at) = unread.iter().position(|spelled| *spelled == name) {
                unread.swap_remove(at);
            }
            let top_level = rules
                .syntax()
                .parent()
                .is_some_and(|parent| parent.kind() == SyntaxKind::SOURCE_FILE);
            let dropped = file_dropped || gated(&rules, true);
            let expansion = (!dropped).then(|| sole_arm_expansion(&rules)).flatten();
            found.push((
                name,
                Definition {
                    file: path.clone(),
                    offset: rules.syntax().text_range().start().into(),
                    top_level,
                    expansion: expansion.map(Arc::from),
                },
            ));
        }
        let mut pasted = BTreeSet::new();
        pasted_macro_names(index, path, tree.syntax(), &mut pasted, &mut unread);
        found.extend(unread.into_iter().map(|name| {
            (
                name,
                Definition {
                    file: path.clone(),
                    offset: 0,
                    top_level: false,
                    expansion: None,
                },
            )
        }));
        if found.is_empty() {
            continue;
        }
        let above = ancestry(index, syntax, path);
        let mut files: BTreeSet<&PathBuf> = above.iter().map(|(parent, _)| parent).collect();
        files.insert(path);
        for (name, definition) in found {
            let by_file = table.entry(name).or_default();
            for file in &files {
                by_file
                    .entry(PathBuf::clone(file))
                    .or_default()
                    .push(definition.clone());
            }
        }
    }
    table
}

/// Adds the macro names spelled in the files that `include!`s of a
/// literal path under `node` paste into `origin`, and in those they paste.
fn pasted_macro_names(
    index: &RustIndex,
    origin: &Path,
    node: &SyntaxNode,
    seen: &mut BTreeSet<PathBuf>,
    names: &mut Vec<String>,
) {
    for call in node.descendants().filter_map(ast::MacroCall::cast) {
        let include = call
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| strip_raw(name.text()) == "include");
        if !include {
            continue;
        }
        let Some(target) = call
            .token_tree()
            .and_then(|arguments| sole_string_literal(&arguments))
            .and_then(|literal| repository_relative_target(origin, Path::new(&literal)))
        else {
            continue;
        };
        if seen.len() >= MAX_PASTED_FILES || !seen.insert(target.clone()) {
            continue;
        }
        let Some(source) = fragment_source(index, &target) else {
            continue;
        };
        names.extend(spelled_macro_names(&source));
        if source.contains("include")
            && let Some(parse) = parse_clean_source_file(&source)
        {
            pasted_macro_names(index, &target, parse.tree().syntax(), seen, names);
        }
    }
}

/// The name after every `macro_rules!` that `source` spells outside
/// comments and strings.
fn spelled_macro_names(source: &str) -> Vec<String> {
    let masked = mask_comments_and_strings(source);
    whole_word_offsets(&masked, "macro_rules")
        .into_iter()
        .filter_map(|offset| {
            let rest = masked[offset + "macro_rules".len()..].trim_start();
            let rest = rest.strip_prefix('!')?.trim_start();
            let rest = rest.strip_prefix("r#").unwrap_or(rest);
            let end = rest
                .find(|character: char| !(character.is_alphanumeric() || character == '_'))
                .unwrap_or(rest.len());
            (end > 0).then(|| rest[..end].to_string())
        })
        .collect()
}

/// The text of a pasted file without the byte-order mark, which the
/// compiler drops.
pub(super) fn fragment_source(index: &RustIndex, target: &Path) -> Option<String> {
    let source = match index.files().get(target) {
        Some(facts) => facts.data().source.to_string(),
        None => unindexed_fragment(index, target)?,
    };
    Some(match source.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_string(),
        None => source,
    })
}

/// The text inside the expansion of a `macro_rules!` with exactly one
/// arm.
fn sole_arm_expansion(rules: &ast::MacroRules) -> Option<String> {
    let body = rules.token_tree()?;
    let mut groups = body.syntax().children().filter_map(ast::TokenTree::cast);
    let _matcher = groups.next()?;
    let expansion = groups.next()?;
    if groups.next().is_some() {
        return None;
    }
    let text = expansion.syntax().text().to_string();
    let mut characters = text.chars();
    characters.next()?;
    characters.next_back()?;
    Some(characters.as_str().to_string())
}

/// The one plain string literal an `include!` holds (`("f")`, `(r"f")`,
/// `("f",)`). `None` for a computed path or a literal with an escape.
pub(super) fn sole_string_literal(arguments: &ast::TokenTree) -> Option<String> {
    if arguments.syntax().children().next().is_some() {
        return None;
    }
    let mut tokens = arguments
        .syntax()
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia());
    let _open = tokens.next()?;
    let literal = tokens.next()?;
    if literal.kind() != SyntaxKind::STRING {
        return None;
    }
    match (
        tokens.next()?.kind(),
        tokens.next().map(|token| token.kind()),
        tokens.next(),
    ) {
        (SyntaxKind::COMMA, Some(_), None) | (_, None, None) => {}
        _ => return None,
    }
    let text = literal.text();
    let raw = text.starts_with('r');
    let inner = text
        .trim_start_matches('r')
        .trim_matches('#')
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))?;
    (raw || !inner.contains('\\')).then(|| inner.to_string())
}
