//! #21350: a free function reached through a module path or a re-export.
//!
//! `fx::rates::scale(2)`, `use fx::rates; rates::scale(2)` and
//! `crate::rates::scale(2)` name the function by its module, and
//! `pub use rates::scale;` or `pub use rates::*;` in the crate root hand it
//! on under the root's own name. Each reading here follows the written path
//! to one module and asks the existing delivery rule whether that module
//! hands over the owner. A step that is renamed, compiled under a `cfg`,
//! written by a macro or not found gives no answer.

use super::{
    FreeOwnerBinding, ModuleScope, OwnerPinSyntax, ScopeContext, composed_root,
    declared_module_names, file_renames_to, file_use_statements, flattened_use_paths,
    module_declaration_is, parse_clean_source_file, partition_name_uses, split_binding_use,
    split_glob_prefix, test_crate_binds_root, use_statement_binds_name, whole_word_offsets,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::attributes_preserve_body;
use crate::analysis::facts::cfg_predicates::attribute_preserves_entry_items;
use crate::analysis::rust_index::{RustIndex, TestSummary};
use ra_ap_syntax::{AstNode, ast, ast::HasAttrs, ast::HasName};
use std::path::{Path, PathBuf};

/// Whether a `mod` declaration carries a `path` attribute spelled in any way
/// but `#[path = "..."]` or `#[path = r"..."]`. The module edges read the plain spelling; with a
/// comment or a space inside the attribute the file they name need not be
/// the file the compiler loads.
pub(super) fn path_attribute_is_unusual(module: &ast::Module) -> bool {
    module.attrs().any(|attribute| {
        let text: String = attribute
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        let raw = attribute.syntax().text().to_string();
        attribute.simple_name().as_deref() == Some("path")
            && !(raw.starts_with("#[") && plain_path_value(&text))
            || (attribute.simple_name().is_none() && text.contains("path"))
    })
}

/// Whether the file does not start with `#!` other than `#![`. The compiler
/// reads `#!`, then a comment or other skipped text, then `[` as an inner
/// attribute, and the readers here take it for an interpreter line.
fn starts_plainly(source: &str) -> bool {
    let start = source.trim_start_matches('\u{feff}');
    !start.starts_with("#!") || start.starts_with("#![")
}

/// Whether `node` carries an attribute named with a raw identifier.
/// `#[r#cfg(..)]` is `cfg`, and the shared cfg reading does not see it.
fn has_raw_attribute(node: &impl ast::HasAttrs) -> bool {
    node.attrs().any(|attribute| {
        attribute
            .path()
            .is_some_and(|path| path.syntax().text().to_string().contains("r#"))
    })
}

/// Whether the attribute text, spaces removed, is `#[path=` and then a string
/// or a raw string literal.
fn plain_path_value(text: &str) -> bool {
    text.strip_prefix("#[path=").is_some_and(|value| {
        value.starts_with('"')
            || value
                .strip_prefix('r')
                .is_some_and(|raw| raw.trim_start_matches('#').starts_with('"'))
    })
}

/// The direct items of the module `stack` of `file`, or none when the path
/// of inline modules is not unique.
fn direct_items(file: &ast::SourceFile, stack: &[String]) -> Option<Vec<ast::Item>> {
    let mut level = file.syntax().clone();
    for segment in stack {
        let mut named = level
            .children()
            .filter_map(ast::Module::cast)
            .filter(|module| {
                module.name().is_some_and(|name| {
                    let text = name.text().to_string();
                    text.strip_prefix("r#").unwrap_or(&text) == segment
                })
            });
        let (Some(module), None) = (named.next(), named.next()) else {
            return None;
        };
        level = module.item_list()?.syntax().clone();
    }
    Some(level.children().filter_map(ast::Item::cast).collect())
}

/// Whether the attribute may replace the item it sits on or write another
/// one beside it. A compiler built-in, a known test harness and a standard
/// derive do not. Any other attribute or derive may be a macro, and so may a
/// known name that one of the `sources` imports from somewhere else.
fn attribute_may_write_items(attribute: &ast::Attr, sources: &[&str]) -> bool {
    let text = attribute.syntax().text().to_string();
    if !attributes_preserve_body([text.as_str()]) && !attribute_preserves_entry_items(&text) {
        return true;
    }
    // Only a derive or a `cfg_attr` names other macros in its arguments.
    let head = text.find(['(', '=', ']']).map_or(&*text, |at| &text[..at]);
    let names = if ["derive", "cfg_attr"]
        .iter()
        .any(|name| head.contains(name))
    {
        &*text
    } else {
        head
    };
    let words: Vec<&str> = names
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
        .collect();
    sources.iter().any(|source| {
        flattened_use_paths(source).iter().any(|import| {
            let path = import.path.trim_start_matches("::");
            let last = path.rsplit("::").next().unwrap_or(path);
            let bound = import.alias.as_deref().unwrap_or(last);
            let known = ["std::", "core::", "alloc::"]
                .iter()
                .any(|root| path.starts_with(root))
                || attributes_preserve_body([format!("#[{path}]").as_str()]);
            words.contains(&bound.trim_start_matches("r#"))
                && (!known || import.alias.is_some())
                && path.contains("::")
        })
    })
}

impl FreeOwnerBinding<'_> {
    /// The text of `file` and of the owner's own files, whose imports may
    /// give an attribute or derive name to a macro.
    fn sources_that_name_attributes<'index>(
        &self,
        file: &Path,
        index: &'index RustIndex,
    ) -> Vec<&'index str> {
        let owner_root = composed_root(self.owner_file, index);
        [file, owner_root.as_path(), self.owner_file.as_path()]
            .into_iter()
            .filter_map(|path| index.files().get(path))
            .map(|facts| -> &str { &facts.data().source })
            .collect()
    }

    /// Whether an attribute or derive on an item directly in the module
    /// `stack` of `file` may be a macro. With `any_item` unset, only the
    /// `use` and `mod` items are read: an item a macro writes beside a named
    /// import of the same name does not compile, so only a macro on the
    /// import itself can change what it names.
    pub(super) fn attribute_may_write_in_module(
        &self,
        file: &Path,
        stack: &[String],
        any_item: bool,
        index: &RustIndex,
    ) -> bool {
        let Some(facts) = index.files().get(file) else {
            return true;
        };
        let source: &str = &facts.data().source;
        if !source.contains('#') {
            return false;
        }
        let Some(items) =
            parse_clean_source_file(source).and_then(|parse| direct_items(&parse.tree(), stack))
        else {
            return true;
        };
        let sources = self.sources_that_name_attributes(file, index);
        items
            .iter()
            .filter(|item| any_item || matches!(item, ast::Item::Use(_) | ast::Item::Module(_)))
            .flat_map(|item| item.attrs())
            .any(|attribute| attribute_may_write_items(&attribute, &sources))
    }

    /// Whether an attribute or derive on any item of the test's file may be
    /// a macro. It could write an import, a module or a value of a name the
    /// test spells, or replace the test itself.
    fn test_file_attribute_may_write(&self, file: &Path, index: &RustIndex) -> bool {
        let Some(facts) = index.files().get(file) else {
            return true;
        };
        let Some(parse) = parse_clean_source_file(&facts.data().source) else {
            return true;
        };
        let sources = self.sources_that_name_attributes(file, index);
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Item::cast)
            .flat_map(|item| item.attrs())
            .any(|attribute| attribute_may_write_items(&attribute, &sources))
    }

    /// This binding with the #21350 routes switched on.
    pub(super) fn following(&self) -> Self {
        Self {
            follow: true,
            doctest: self.doctest,
            name: self.name,
            owner_file: self.owner_file,
            owner_start_line: self.owner_start_line,
        }
    }

    /// Whether the #21350 routes may be read for `test` at all. They rest
    /// on the written imports, so nothing may write another one unseen: no
    /// macro call, `include!`, attribute macro or custom derive among the
    /// items of the test's file, and no
    /// first line the compiler may read as an attribute that removes the
    /// test's file, the owner's file or a module above it.
    pub(super) fn followed_reading_admits(
        &self,
        test: &TestSummary,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let plain_start = |file: &Path| {
            index
                .files()
                .get(file)
                .is_some_and(|facts| starts_plainly(&facts.data().source))
        };
        let plain_attributes = |file: &Path| {
            // `#[r#cfg(..)]` is `cfg`, and the shared cfg reading does not
            // see it.
            index.files().get(file).is_some_and(|facts| {
                let source: &str = &facts.data().source;
                !mask_comments_and_strings(source).contains("r#cfg")
            })
        };
        let parents_plain = index
            .execution_context(self.owner_file)
            .is_some_and(|context| {
                context.edges.iter().all(|edge| {
                    plain_start(&edge.parent)
                        && plain_attributes(&edge.parent)
                        && !module_declaration_is(
                            index,
                            &edge.parent,
                            &edge.declaration,
                            edge.line,
                            |module| has_raw_attribute(module) || path_attribute_is_unusual(module),
                        )
                })
            });
        !self.follow
            && index.doctest_source(test).is_none()
            && plain_start(&test.file)
            && plain_start(self.owner_file)
            && plain_attributes(self.owner_file)
            && plain_attributes(&test.file)
            && parents_plain
            // A build may drop a conditional import, and then a glob beside
            // it supplies the name.
            && !mask_comments_and_strings(&test.body).contains("cfg")
            && syntax.file_scopes(index, &test.file).is_some_and(|scopes| {
                scopes.scopes.iter().all(|scope| {
                    scope.macro_calls.is_empty() && scope.conditional_uses.is_empty()
                })
            })
            && !self.test_file_attribute_may_write(&test.file, index)
    }

    /// Whether no build drops or replaces the module `stack` of `file`: the
    /// file and every file that mounts it carry no `cfg`, and each inline
    /// module on `stack` is the only one of its name there and carries no
    /// attribute that names `cfg` or may be a macro. No macro attribute sits
    /// on a `use` or `mod` item of the module either.
    pub(super) fn followed_module_is_plain(
        &self,
        file: &Path,
        stack: &[String],
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let Some(facts) = index.files().get(file) else {
            return false;
        };
        let source: &str = &facts.data().source;
        if !starts_plainly(source)
            || syntax.file_cfg_gated(index, file)
            || mask_comments_and_strings(source).contains("r#cfg")
            || self.attribute_may_write_in_module(file, stack, false, index)
        {
            return false;
        }
        if stack.is_empty() {
            return true;
        }
        let Some(parse) = parse_clean_source_file(source) else {
            return false;
        };
        let sources = self.sources_that_name_attributes(file, index);
        let names_cfg = |attribute: ast::Attr| {
            attribute.syntax().text().to_string().contains("cfg")
                || attribute_may_write_items(&attribute, &sources)
        };
        let mut level = parse.tree().syntax().clone();
        for segment in stack {
            let mut named = level
                .children()
                .filter_map(ast::Module::cast)
                .filter(|module| {
                    module.name().is_some_and(|name| {
                        let text = name.text().to_string();
                        text.strip_prefix("r#").unwrap_or(&text) == segment
                    })
                });
            let (Some(module), None) = (named.next(), named.next()) else {
                return false;
            };
            let Some(items) = module.item_list() else {
                return false;
            };
            if module.attrs().any(names_cfg)
                || items
                    .syntax()
                    .children()
                    .filter_map(ast::Attr::cast)
                    .any(names_cfg)
            {
                return false;
            }
            level = items.syntax().clone();
        }
        true
    }

    /// The child module `first` of a crate root file. A path that starts
    /// with a child module's name means that module in the root in every
    /// edition; below the root the 2015 edition reads the same spelling from
    /// the crate root, so only the root is read here.
    pub(super) fn root_child_module(
        first: &str,
        scope: ScopeContext<'_>,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> Option<(PathBuf, Vec<String>)> {
        if !scope.stack.is_empty() || composed_root(scope.file, index) != scope.file {
            return None;
        }
        let (file, stack) =
            Self::local_module_child(scope.file, scope.stack, first, index, syntax)?;
        (file == scope.file
            || Self::child_declared_in(scope.file, scope.stack, &file, index, syntax))
        .then_some((file, stack))
    }

    /// Whether `source` gives the name `module` to a module of its own or
    /// to an import, so a path that starts with it need not start at the
    /// crate of that name.
    pub(super) fn source_binds_module_name(source: &str, module: &str) -> bool {
        if !source.contains(module) {
            return false;
        }
        let masked = mask_comments_and_strings(source);
        declared_module_names(&masked).contains(&module)
            || file_use_statements(source)
                .iter()
                .any(|statement| use_statement_binds_name(statement, module))
            || flattened_use_paths(source).iter().any(|import| {
                // `use twin::fx::{self};` binds `fx`.
                let path = import.path.strip_suffix("::self").unwrap_or(&import.path);
                let bound = import
                    .alias
                    .as_deref()
                    .or_else(|| path.rsplit("::").next())
                    .map(|name| name.trim_start_matches("r#"));
                bound == Some(module) && path.trim_start_matches("::").contains("::")
            })
    }

    /// Whether `first`, read from `scope_file`, may name something other
    /// than the crate of that name. An `extern crate .. as first;`, a module
    /// or an import of the name in any file of the test's crate takes it
    /// from the dependency, and so may a glob import there. The owner's
    /// crate root may not hold a module or a rename of the name either: a
    /// glob import of the crate would bring it into the test.
    pub(super) fn crate_name_may_be_rebound(
        &self,
        first: &str,
        scope_file: &Path,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let roots = syntax.target_roots(index);
        let Some(test_root) = roots.root(scope_file, index) else {
            return true;
        };
        let owner_root = composed_root(self.owner_file, index);
        let key = (
            test_root,
            format!("followed {first} for {}", owner_root.display()),
        );
        if let Some(known) = syntax.path_memo.borrow().test_crate_binds.get(&key) {
            return *known;
        }
        let raw = format!("r#{first}");
        let binds = |source: &str| {
            file_renames_to(source, first)
                || file_renames_to(source, &raw)
                || Self::source_binds_module_name(source, first)
        };
        let rebound = index
            .files()
            .get(&owner_root)
            .is_none_or(|facts| binds(&facts.data().source))
            || index.files().iter().any(|(path, facts)| {
                let source: &str = &facts.data().source;
                roots.may_belong(path, &key.0, index)
                    && (binds(source)
                        || flattened_use_paths(source).iter().any(|import| {
                            import.path.ends_with("::*")
                                && import
                                    .path
                                    .trim_start_matches("::")
                                    .split("::")
                                    .next()
                                    .is_none_or(|root| root.trim_start_matches("r#") != first)
                        }))
            });
        syntax
            .path_memo
            .borrow_mut()
            .test_crate_binds
            .insert(key, rebound);
        rebound
    }

    /// [`Self::resolve_use_prefix`] for a path as written. A path that does
    /// not start with `::` may start at a child module of the crate root.
    #[allow(
        clippy::too_many_arguments,
        reason = "policy:21350: the written path beside the use-prefix walk's own arguments"
    )]
    pub(super) fn resolve_written_use(
        &self,
        written: &str,
        first: &str,
        segments: &[&str],
        scope: ScopeContext<'_>,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
        reexport_hops: u8,
    ) -> Option<(PathBuf, Vec<String>)> {
        if self.follow
            && !written.trim_start().starts_with("::")
            && let Some((file, stack)) = Self::root_child_module(first, scope, index, syntax)
        {
            return self.resolve_module_path(
                index,
                syntax,
                scope,
                &file,
                &stack,
                segments,
                reexport_hops,
            );
        }
        self.resolve_use_prefix(first, segments, scope, index, syntax, reexport_hops)
    }

    /// Whether `file` declares its out-of-line child `child` in the module
    /// `stack`. A `mod rates;` at the top of the file is not the `rates` of
    /// an inline module beside it.
    pub(super) fn child_declared_in(
        file: &Path,
        stack: &[String],
        child: &Path,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let Some(context) = index.execution_context(child) else {
            return false;
        };
        let mut direct = context
            .edges
            .iter()
            .filter(|edge| edge.child == child && edge.parent == file);
        let (Some(edge), None) = (direct.next(), direct.next()) else {
            return false;
        };
        // A `mod` inside a function body is that block's module.
        if edge.block_level {
            return false;
        }
        let Some(facts) = index.files().get(file) else {
            return false;
        };
        syntax.file_scopes(index, file).is_some_and(|scopes| {
            scopes
                .scope_at(&facts.data().source, edge.line)
                .is_some_and(|scope| scope.stack == stack)
        })
    }

    /// Whether the one glob import of `target` names the owner's module.
    ///
    /// With one glob and no import of the name, the name in `target` is the
    /// owner or nothing. A second glob could supply the name when the first
    /// cannot see a private owner, so two globs give no answer.
    pub(super) fn sole_glob_names_owner_module(
        &self,
        target: &ModuleScope,
        context: ScopeContext<'_>,
        owner_inline: &[String],
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        if !self.follow {
            return false;
        }
        let (bindings, globs) = partition_name_uses(&target.uses, self.name);
        let [glob] = globs.as_slice() else {
            return false;
        };
        // A macro, a derive or an `include!` in the module may write an item of the
        // name, and an item takes the name from a glob.
        if !bindings.is_empty()
            || target.conditional_uses.contains(glob)
            || !target.macro_calls.is_empty()
            || !target.macro_defs.is_empty()
            || self.attribute_may_write_in_module(context.file, context.stack, true, index)
        {
            return false;
        }
        let Some((first, prefix)) = split_glob_prefix(&glob.path) else {
            return false;
        };
        self.resolve_written_use(&glob.path, first, &prefix, context, index, syntax, 0)
            .is_some_and(|(file, stack)| {
                file == *self.owner_file && stack.as_slice() == owner_inline
            })
    }

    /// Whether `prefix::name` walks, module by module, to a module that
    /// hands over the owner. The path starts at `crate` from a test of the
    /// owner's crate, at a name of the owner's library, or at a module the
    /// test's own scope imports once (`use fx::rates;`).
    pub(super) fn path_walks_to_owner(
        &self,
        prefix: &str,
        test: &TestSummary,
        test_source: &str,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let segments: Vec<&str> = prefix.split("::").collect();
        let Some((root, rest)) = segments.split_first() else {
            return false;
        };
        // A doc example is its own crate, and `self` and `super` are read by
        // the same-file rule.
        if index.doctest_source(test).is_some()
            || matches!(*root, "self" | "super" | "")
            || rest
                .iter()
                .any(|segment| matches!(*segment, "self" | "super" | "crate" | ""))
        {
            return false;
        }
        let roots = syntax.target_roots(index);
        let Some(owner_root) = roots.root(self.owner_file, index) else {
            return false;
        };
        if composed_root(self.owner_file, index) != owner_root {
            return false;
        }
        let Some(nesting) =
            syntax.item_nesting(index, self.owner_file, self.name, self.owner_start_line)
        else {
            return false;
        };
        let own_invocation = index.files().get(self.owner_file).and_then(|facts| {
            crate::analysis::syntax::generated_owner_invocation_start(
                &facts.data().source,
                self.owner_start_line,
                self.name,
            )
        });
        if nesting.cfg_gated
            || syntax.file_cfg_gated(index, self.owner_file)
            || syntax.crate_may_hide_name(
                index,
                &owner_root,
                self.name,
                roots,
                self.owner_file,
                own_invocation,
            )
        {
            return false;
        }
        // An import, a module or an `extern crate` in the test body may give
        // any name on the path another meaning.
        let body = mask_comments_and_strings(&test.body);
        if ["use", "mod", "extern"]
            .iter()
            .any(|word| !whole_word_offsets(&body, word).is_empty())
        {
            return false;
        }
        let start = match *root {
            "crate" => (roots.root(&test.file, index).as_ref() == Some(&owner_root))
                .then(|| (owner_root.clone(), Vec::new())),
            _ if self.library_root_names_owner(root, test, test_source, index, syntax) => (!self
                .crate_name_may_be_rebound(root, &test.file, index, syntax))
            .then(|| (owner_root.clone(), Vec::new())),
            _ => self.imported_module(root, test, test_source, index, syntax),
        };
        let Some((file, stack)) = start else {
            return false;
        };
        let context = ScopeContext {
            file: &test.file,
            source: test_source,
            stack: &[],
        };
        self.resolve_module_path(index, syntax, context, &file, &stack, rest, 1)
            .is_some_and(|(file, stack)| {
                self.resolved_module_delivers_owner(file, stack, &nesting.modules, index, syntax)
            })
    }

    /// The module `name` that the test's own module scope imports with one
    /// plain `use ..::name;`. The test body may spell the name only as the
    /// start of a path: an item, a local import or a macro argument of that
    /// name there could take its place, and so could a glob import.
    fn imported_module(
        &self,
        name: &str,
        test: &TestSummary,
        test_source: &str,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> Option<(PathBuf, Vec<String>)> {
        let masked = mask_comments_and_strings(&test.body);
        if whole_word_offsets(&masked, name)
            .into_iter()
            .any(|at| !masked[at + name.len()..].starts_with("::") || masked[..at].ends_with("r#"))
            || flattened_use_paths(&test.body)
                .iter()
                .any(|import| import.path.ends_with('*'))
        {
            return None;
        }
        let scopes = syntax.file_scopes(index, &test.file)?;
        let scope = scopes.scope_of_test(test_source, test)?;
        let (bindings, _) = partition_name_uses(&scope.uses, name);
        let [binding] = bindings.as_slice() else {
            return None;
        };
        // `use twin::rates::{self};` binds the name too.
        let binders = scope
            .uses
            .iter()
            .filter(|import| {
                let path = import.path.strip_suffix("::self").unwrap_or(&import.path);
                let bound = import
                    .alias
                    .as_deref()
                    .or_else(|| path.rsplit("::").next())
                    .map(|bound| bound.trim_start_matches("r#"));
                bound == Some(name)
            })
            .count();
        if binders != 1 {
            return None;
        }
        if binding.alias.is_some()
            || scope.conditional_uses.contains(binding)
            || scope.has_twin(name)
        {
            return None;
        }
        let (first, middle) = split_binding_use(binding, name)?;
        // Another import may give the crate's name to something else.
        if !matches!(first, "crate" | "self" | "super")
            && test_crate_binds_root(test, first, index, syntax)
        {
            return None;
        }
        let context = ScopeContext {
            file: &test.file,
            source: test_source,
            stack: &scope.stack,
        };
        let (file, stack) =
            self.resolve_written_use(&binding.path, first, &middle, context, index, syntax, 1)?;
        self.resolve_module_path(index, syntax, context, &file, &stack, &[name], 1)
    }
}
