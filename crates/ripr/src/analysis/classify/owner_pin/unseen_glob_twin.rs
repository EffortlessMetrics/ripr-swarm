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

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ra_ap_syntax::ast::{self, HasAttrs, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, SyntaxKind};

use super::unseen_rebinding::{gated, macro_use_mount_reaches, module_items, share_a_root};
use super::{OwnerPinSyntax, RustIndex, flattened_use_paths, strip_raw, unindexed_fragment};
use crate::analysis::facts::repository_relative_target;
use crate::analysis::syntax::parse_clean_source_file;

/// How many pastes and expansions one reading follows.
const MAX_HOPS: usize = 8;

/// Every `macro_rules!` of the indexed files by name: its file and, when
/// it sits at module level under no `cfg` and has one arm, the text
/// inside that arm's expansion.
pub(super) type MacroTable = BTreeMap<String, Vec<Definition>>;

/// One `macro_rules!` definition.
#[derive(Clone, Debug)]
pub(super) struct Definition {
    file: PathBuf,
    /// Where it starts in its file.
    offset: u32,
    /// Whether it sits among the file's own items.
    top_level: bool,
    /// The text inside its one arm's expansion.
    expansion: Option<String>,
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
            ast::Item::Static(item) if declared => !gated(item, true) && self.names(item.name()),
            ast::Item::Const(item) if declared => !gated(item, true) && self.names(item.name()),
            ast::Item::Fn(item) if declared => !gated(item, true) && self.names(item.name()),
            ast::Item::Struct(item) if declared => {
                !gated(item, true)
                    && self.names(item.name())
                    && !matches!(item.field_list(), Some(ast::FieldList::RecordFieldList(_)))
            }
            _ => false,
        })
    }

    fn names(&self, name: Option<ast::Name>) -> bool {
        name.is_some_and(|name| strip_raw(name.text()) == self.name)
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
        // An import, a module or another crate's macros may give the
        // name to something else in the file that writes the call.
        if self.file_may_rebind_macro(origin, &called) {
            return false;
        }
        if matches!(
            called.as_str(),
            "include" | "std::include" | "core::include" | "::std::include" | "::core::include"
        ) {
            // A local `include` macro would take the bare name.
            // Which crate reads the paste decides, so a paste holding such
            // a call is not remembered for other crates.
            if called == "include" && self.macro_table().contains_key("include") {
                self.scope_read.set(true);
                if !self.definitions("include").is_empty() {
                    return false;
                }
            }
            return sole_string_literal(&arguments)
                .and_then(|literal| repository_relative_target(origin, Path::new(&literal)))
                .is_some_and(|target| {
                    // One reading per pasted file, however many modules
                    // paste it.
                    let key = (
                        target.clone(),
                        vec![String::from("include!")],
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
        let source = match self.index.files().get(target) {
            Some(facts) => facts.data().source.to_string(),
            None => unindexed_fragment(self.index, target)?,
        };
        // The compiler drops a byte-order mark.
        let parse = parse_clean_source_file(source.strip_prefix('\u{feff}').unwrap_or(&source))?;
        let items: Vec<ast::Item> = parse.tree().items().collect();
        Some(self.items_write_twin(&items, target, hops + 1, true))
    }

    fn macro_call_writes_twin(&self, called: &str, origin: &Path, hops: usize) -> bool {
        if called.contains("::") {
            return false;
        }
        // The one definition of the macro in this crate, with one arm
        // whose expansion is plain items.
        self.scope_read.set(true);
        let definitions = self.definitions(called);
        let [definition] = definitions.as_slice() else {
            return false;
        };
        let Some(expansion) = &definition.expansion else {
            return false;
        };
        // The definition is shown to be in textual scope at the call:
        // earlier in the same file, or in a file a `#[macro_use] mod`
        // mounts before it.
        let in_scope = definition.top_level
            && if definition.file == self.crate_file {
                definition.offset < self.call_offset.get()
            } else {
                macro_use_mount_reaches(
                    self.index,
                    self.syntax,
                    &definition.file,
                    self.crate_file,
                    self.call_offset.get(),
                )
            };
        if !in_scope {
            return false;
        }
        let Some(parse) = parse_clean_source_file(expansion) else {
            return false;
        };
        let items: Vec<ast::Item> = parse.tree().items().collect();
        // A paste the expansion writes starts from the caller's file.
        self.items_write_twin(&items, origin, hops + 1, true)
    }

    /// Whether `file` spells something that may take the macro name
    /// `called` from the builtin or from the crate's own definition: an
    /// import or alias of its last segment, a module named like its
    /// first, or `#[macro_use] extern crate`. A file the index does not
    /// hold is taken to.
    fn file_may_rebind_macro(&self, file: &Path, called: &str) -> bool {
        let Some(tree) = self
            .index
            .source_syntax
            .get(self.index, file)
            .and_then(|syntax| syntax.tree())
        else {
            return self.index.files().get(file).is_some();
        };
        let last = called.rsplit("::").next().unwrap_or(called);
        let first = called
            .trim_start_matches("::")
            .split("::")
            .next()
            .filter(|_| called.contains("::"));
        tree.syntax().descendants().any(|node| {
            if let Some(item) = ast::Use::cast(node.clone()) {
                return flattened_use_paths(&item.syntax().text().to_string())
                    .iter()
                    .any(|use_path| match use_path.alias.as_deref() {
                        Some(alias) => strip_raw(alias) == last,
                        None => use_path
                            .path
                            .rsplit("::")
                            .next()
                            .is_some_and(|segment| strip_raw(segment) == last),
                    });
            }
            if let Some(module) = ast::Module::cast(node.clone()) {
                return first.is_some_and(|first| {
                    module
                        .name()
                        .is_some_and(|name| strip_raw(name.text()) == first)
                });
            }
            ast::ExternCrate::cast(node)
                .is_some_and(|item| item.syntax().text().to_string().contains("macro_use"))
        })
    }

    fn macro_table(&self) -> &MacroTable {
        self.syntax
            .macro_table
            .get_or_init(|| macro_table(self.index))
    }

    /// The definitions of `called` in the files some target compiles
    /// together with the crate's file.
    fn definitions(&self, called: &str) -> Vec<Definition> {
        self.macro_table()
            .get(called)
            .into_iter()
            .flatten()
            .filter(|definition| {
                definition.file == self.crate_file
                    || share_a_root(self.index, self.syntax, &definition.file, self.crate_file)
            })
            .cloned()
            .collect()
    }
}

fn macro_table(index: &RustIndex) -> MacroTable {
    let mut table = MacroTable::new();
    for (path, facts) in index.files().iter() {
        if !facts.data().source.contains("macro_rules") {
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
        let file_dropped = tree.attrs().any(|attr| {
            let text = attr.syntax().text().to_string();
            text.contains("cfg")
        });
        for rules in tree
            .syntax()
            .descendants()
            .filter_map(ast::MacroRules::cast)
        {
            let Some(name) = rules.name() else {
                continue;
            };
            let top_level = rules
                .syntax()
                .parent()
                .is_some_and(|parent| parent.kind() == SyntaxKind::SOURCE_FILE);
            let dropped = file_dropped || gated(&rules, true);
            let expansion = (!dropped).then(|| sole_arm_expansion(&rules)).flatten();
            table
                .entry(strip_raw(name.text()).to_string())
                .or_default()
                .push(Definition {
                    file: path.clone(),
                    offset: rules.syntax().text_range().start().into(),
                    top_level,
                    expansion,
                });
        }
    }
    table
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
fn sole_string_literal(arguments: &ast::TokenTree) -> Option<String> {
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
