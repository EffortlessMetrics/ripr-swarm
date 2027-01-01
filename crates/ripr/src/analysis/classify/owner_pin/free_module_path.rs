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
    FreeOwnerBinding, MacroItemScope, ModuleScope, OwnerPinSyntax, ScopeContext, composed_root,
    declared_module_names, file_renames_to, file_use_statements, flattened_use_paths,
    module_declaration_is, parse_clean_source_file, partition_name_uses, split_binding_use,
    split_glob_prefix, test_crate_binds_root, use_statement_binds_name, whole_word_offsets,
};
use crate::analysis::classify::reveal::UsePath;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::BUILT_IN_TEST_ATTRIBUTE_PATHS;
use crate::analysis::facts::inert_attribute::{
    BUILTIN_DERIVES, attribute_is_inert_builtin, builtin_derive_only,
};
use crate::analysis::rust_index::{RustIndex, TestSummary};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, ast, ast::HasAttrs, ast::HasName};
use std::path::{Path, PathBuf};

/// How many re-exports the followed reading takes before the one that names
/// the owner's module (#22700).
pub(super) const FURTHER_REEXPORTS: u8 = 3;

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

/// Whether every import of a test body stands in its outer block, where it
/// holds for each call of the test.
pub(super) fn imports_stand_in_the_outer_block(body: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    let Some(start) = whole_word_offsets(&masked, "fn").first().copied() else {
        return false;
    };
    whole_word_offsets(&masked, "use").into_iter().all(|at| {
        let before = masked.get(start..at).unwrap_or_default();
        before.matches('{').count() == before.matches('}').count() + 1
    })
}

/// Whether each import has a space after `use`. The import readers here miss
/// `use{tw::scale};` and `use::tw::scale;`.
fn imports_are_spaced(source: &str) -> bool {
    let masked = mask_comments_and_strings(source);
    whole_word_offsets(&masked, "use").into_iter().all(|at| {
        // `impl Trait + use<'a>` is no import.
        masked[at + "use".len()..].starts_with(|ch: char| ch.is_ascii_whitespace() || ch == '<')
            || masked[..at].ends_with("r#")
    })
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
pub(super) fn direct_items(file: &ast::SourceFile, stack: &[String]) -> Option<Vec<ast::Item>> {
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

/// Compiler built-ins beside [`attribute_is_inert_builtin`]'s that write no
/// item. No import can take a built-in attribute's name.
const OTHER_BUILTIN_ATTRIBUTES: &[&str] = &[
    "automatically_derived",
    "cfg",
    "ignore",
    "macro_export",
    "macro_use",
    "no_mangle",
    "path",
    "should_panic",
];

/// Attribute paths beside [`BUILT_IN_TEST_ATTRIBUTE_PATHS`] that write no
/// item but their own.
const OTHER_HARNESS_ATTRIBUTE_PATHS: &[&str] = &["rustfmt::skip", "serial_test::serial"];

/// Whether the attribute is one of [`OTHER_BUILTIN_ATTRIBUTES`].
pub(super) fn is_other_builtin_attribute(attribute: &ast::Attr) -> bool {
    attribute_path(attribute).is_some_and(|path| OTHER_BUILTIN_ATTRIBUTES.contains(&path.as_str()))
}

fn is_harness_attribute(path: &str) -> bool {
    BUILT_IN_TEST_ATTRIBUTE_PATHS.contains(&path) || OTHER_HARNESS_ATTRIBUTE_PATHS.contains(&path)
}

/// The path of an attribute, spaces removed; none when it is not a plain
/// path (a comment or a raw identifier in it, for example).
fn attribute_path(attribute: &ast::Attr) -> Option<String> {
    let text = attribute.syntax().text().to_string();
    let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
    let body = compact.strip_prefix("#[")?;
    let path = &body[..body.find(['(', '=', ']'])?];
    (!path.is_empty()
        && !path.starts_with(':')
        && path
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | ':')))
    .then(|| path.to_string())
}

/// What the imports of one file do to a macro name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NameImport {
    None,
    /// Only plain imports of a known harness or of the standard library.
    Known,
    Other,
}

fn name_import(source: &str, name: &str) -> NameImport {
    if !source.contains(name) {
        return NameImport::None;
    }
    let mut found = NameImport::None;
    for import in flattened_use_paths(source) {
        let path = import.path.trim_start_matches("::");
        let path = path.strip_suffix("::self").unwrap_or(path);
        let last = path.rsplit("::").next().unwrap_or(path);
        let bound = import.alias.as_deref().unwrap_or(last);
        if bound.trim_start_matches("r#") != name {
            continue;
        }
        let standard = ["std::", "core::", "alloc::"]
            .iter()
            .any(|root| path.starts_with(root));
        if import.alias.is_some() || !(standard || is_harness_attribute(path) || path == name) {
            return NameImport::Other;
        }
        found = NameImport::Known;
    }
    found
}

/// The crates the imports of `name` in `source` start at.
fn import_roots(source: &str, name: &str) -> Vec<String> {
    if !source.contains(name) {
        return Vec::new();
    }
    flattened_use_paths(source)
        .iter()
        .filter(|import| import.path.rsplit("::").next() == Some(name))
        .filter_map(|import| {
            let (root, _) = import.path.trim_start_matches("::").split_once("::")?;
            Some(root.to_string())
        })
        .collect()
}

/// Whether any file gives the crate name `root` to something else: a module,
/// an import or an `extern crate .. as root;`.
fn crate_root_rebound(root: &str, index: &RustIndex, syntax: &OwnerPinSyntax) -> bool {
    if let Some(known) = syntax.path_memo.borrow().rebound_crate_names.get(root) {
        return *known;
    }
    let rebound = index.files().iter().any(|(_, facts)| {
        let source: &str = &facts.data().source;
        source.contains(root)
            && (file_renames_to(source, root)
                || file_renames_to(source, &format!("r#{root}"))
                || name_import(source, root) == NameImport::Other
                || declared_module_names(&mask_comments_and_strings(source)).contains(&root))
    });
    syntax
        .path_memo
        .borrow_mut()
        .rebound_crate_names
        .insert(root.to_string(), rebound);
    rebound
}

/// Whether `source` brings the macros of a crate in by
/// `#[macro_use] extern crate ..;`, which names none of them.
fn imports_macros_unnamed(source: &str) -> bool {
    source.contains("macro_use")
        && parse_clean_source_file(source).is_none_or(|parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::ExternCrate::cast)
                .any(|item| {
                    item.attrs().any(|attribute| {
                        attribute.syntax().text().to_string().contains("macro_use")
                    })
                })
        })
}

impl FreeOwnerBinding<'_> {
    /// The text of `file`, of its crate root and of the owner's own files,
    /// whose imports may give a macro's name to another macro.
    fn sources_that_name_macros<'index>(
        &self,
        file: &Path,
        index: &'index RustIndex,
    ) -> Vec<&'index str> {
        let file_root = composed_root(file, index);
        let owner_root = composed_root(self.owner_file, index);
        [
            file,
            file_root.as_path(),
            owner_root.as_path(),
            self.owner_file.as_path(),
        ]
        .into_iter()
        .filter_map(|path| index.files().get(path))
        .map(|facts| -> &str { &facts.data().source })
        .collect()
    }

    /// Whether an attribute among `attributes`, all on one item of `file`,
    /// may be a macro that replaces the item or writes another one beside
    /// it. Only these are known not to: a compiler built-in, `#[test]`, a
    /// harness attribute written by its full path or imported by it, and a
    /// derive of bare standard names. The last three are names an import can
    /// give to another macro, so none may. A `cfg_attr` may apply anything.
    fn attributes_may_write_items(
        &self,
        attributes: &[ast::Attr],
        file: &Path,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let sources = || self.sources_that_name_macros(file, index);
        let name_taken = |name: &str| {
            sources().iter().any(|source| {
                name_import(source, name) == NameImport::Other
                    || import_roots(source, name)
                        .iter()
                        .any(|root| crate_root_rebound(root, index, syntax))
            })
        };
        let unnamed = || {
            sources()
                .iter()
                .any(|source| imports_macros_unnamed(source))
        };
        let imported = |name: &str| {
            index
                .files()
                .get(file)
                .is_some_and(|facts| name_import(&facts.data().source, name) == NameImport::Known)
        };
        let paths: Vec<Option<String>> = attributes.iter().map(attribute_path).collect();
        let is_rstest =
            |path: &Option<String>| matches!(path.as_deref(), Some("rstest" | "rstest::rstest"));
        attributes.iter().zip(&paths).any(|(attribute, path)| {
            let Some(path) = path.as_deref() else {
                return true;
            };
            if attribute_is_inert_builtin(attribute) || OTHER_BUILTIN_ATTRIBUTES.contains(&path) {
                return false;
            }
            if path == "derive" {
                let text = attribute.syntax().text().to_string();
                return !builtin_derive_only(attribute)
                    || unnamed()
                    || BUILTIN_DERIVES
                        .iter()
                        .any(|name| text.contains(name) && name_taken(name));
            }
            if path == "test" {
                return unnamed() || name_taken("test");
            }
            // `#[case(..)]` is read by the `rstest` above it.
            if path == "case" {
                return !paths.iter().any(is_rstest);
            }
            if let Some((root, _)) = path.split_once("::") {
                return !is_harness_attribute(path) || crate_root_rebound(root, index, syntax);
            }
            let known = BUILT_IN_TEST_ATTRIBUTE_PATHS.contains(&path) || path == "serial";
            !known || unnamed() || !imported(path) || name_taken(path)
        })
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
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let scope = MacroItemScope::Module {
            stack: stack.to_vec(),
            any_item,
        };
        self.macro_may_write(file, scope, index, syntax)
    }

    /// The same for every item of the test's file, at any depth. A macro
    /// there could write an import, a module or a value of a name the test
    /// spells, or replace the test itself.
    fn test_file_attribute_may_write(
        &self,
        file: &Path,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        self.macro_may_write(file, MacroItemScope::WholeFile, index, syntax)
    }

    fn macro_may_write(
        &self,
        file: &Path,
        scope: MacroItemScope,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let key = (file.to_path_buf(), scope, self.owner_file.clone());
        if let Some(known) = syntax.path_memo.borrow().macro_written_items.get(&key) {
            return *known;
        }
        let written = self.macro_may_write_uncached(file, &key.1, index, syntax);
        syntax
            .path_memo
            .borrow_mut()
            .macro_written_items
            .insert(key, written);
        written
    }

    fn macro_may_write_uncached(
        &self,
        file: &Path,
        scope: &MacroItemScope,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let Some(facts) = index.files().get(file) else {
            return true;
        };
        let source: &str = &facts.data().source;
        if !source.contains('#') {
            return false;
        }
        let Some(parse) = parse_clean_source_file(source) else {
            return true;
        };
        let tree = parse.tree();
        let items = match scope {
            MacroItemScope::WholeFile => tree
                .syntax()
                .descendants()
                .filter_map(ast::Item::cast)
                .collect(),
            MacroItemScope::Module { stack, any_item } => {
                let Some(mut items) = direct_items(&tree, stack) else {
                    return true;
                };
                if !any_item {
                    items.retain(|item| matches!(item, ast::Item::Use(_) | ast::Item::Module(_)));
                }
                items
            }
        };
        items.iter().any(|item| {
            let attributes: Vec<ast::Attr> = item.attrs().collect();
            !attributes.is_empty()
                && self.attributes_may_write_items(&attributes, file, index, syntax)
        })
    }

    /// This binding with the #21350 routes switched on.
    pub(super) fn following(&self) -> Self {
        Self {
            follow: true,
            route: Default::default(),
            body_binds_head: self.body_binds_head,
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
        !self.follow
            && index.doctest_source(test).is_none()
            // A build may drop a conditional import, and then a glob beside
            // it supplies the name.
            && !mask_comments_and_strings(&test.body).contains("cfg")
            && self.followed_files_admit(&test.file, index, syntax)
    }

    /// The part of [`Self::followed_reading_admits`] that is the same for
    /// every test of `test_file`.
    fn followed_files_admit(
        &self,
        test_file: &Path,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let key = (test_file.to_path_buf(), self.owner_file.clone());
        if let Some(known) = syntax.path_memo.borrow().followed_files.get(&key) {
            return *known;
        }
        let admits = self.followed_files_admit_uncached(test_file, index, syntax);
        syntax
            .path_memo
            .borrow_mut()
            .followed_files
            .insert(key, admits);
        admits
    }

    fn followed_files_admit_uncached(
        &self,
        test_file: &Path,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let plain_start = |file: &Path| {
            index.files().get(file).is_some_and(|facts| {
                let source: &str = &facts.data().source;
                starts_plainly(source) && imports_are_spaced(source)
            })
        };
        let plain_attributes = |file: &Path| {
            // `#[r#cfg(..)]` is `cfg`, and the shared cfg reading does not
            // see it.
            index.files().get(file).is_some_and(|facts| {
                let source: &str = &facts.data().source;
                !mask_comments_and_strings(source).contains("r#cfg")
            })
        };
        // A file above the test may drop it from the build as well.
        let parents_plain = [self.owner_file.as_path(), test_file].iter().all(|file| {
            index.execution_context(file).is_some_and(|context| {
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
            })
        });
        plain_start(test_file)
            && plain_start(self.owner_file)
            && plain_attributes(self.owner_file)
            && plain_attributes(test_file)
            && parents_plain
            && syntax.file_scopes(index, test_file).is_some_and(|scopes| {
                scopes
                    .scopes
                    .iter()
                    .all(|scope| scope.macro_calls.is_empty() && scope.conditional_uses.is_empty())
            })
            && !self.test_file_attribute_may_write(test_file, index, syntax)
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
            || !imports_are_spaced(source)
            || syntax.file_cfg_gated(index, file)
            || mask_comments_and_strings(source).contains("r#cfg")
            || self.attribute_may_write_in_module(file, stack, false, index, syntax)
        {
            return false;
        }
        if stack.is_empty() {
            return true;
        }
        let Some(parse) = parse_clean_source_file(source) else {
            return false;
        };
        let names_cfg =
            |attribute: ast::Attr| attribute.syntax().text().to_string().contains("cfg");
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
            let attributes: Vec<ast::Attr> = module.attrs().collect();
            if attributes.iter().cloned().any(names_cfg)
                || self.attributes_may_write_items(&attributes, file, index, syntax)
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

    /// The child module `first` of `scope`. A path that starts with a child
    /// module's name means that module in a crate root in every edition.
    /// Below the root the 2015 edition reads the same spelling from the crate
    /// root, so there the package must be of a later one (#22700).
    pub(super) fn written_child_module(
        first: &str,
        scope: ScopeContext<'_>,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> Option<(PathBuf, Vec<String>)> {
        if (!scope.stack.is_empty() || composed_root(scope.file, index) != scope.file)
            && index.member_crates.use_paths_start_at_the_root(scope.file)
        {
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

    /// The crate root of the one other workspace library that `first` names in
    /// `scope`'s crate (#22716). A second crate may hand on the owner:
    /// `pub use fx::scale;` in `facade`, and `use facade::scale;` in a test.
    pub(super) fn facade_crate_root(
        &self,
        first: &str,
        scope: ScopeContext<'_>,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> Option<PathBuf> {
        if first.is_empty()
            || self.krate_root_names_owner_crate(first, scope.file, scope.source, index)
        {
            return None;
        }
        let owner_root = composed_root(self.owner_file, index);
        let mut named = index
            .member_crates
            .library_root_files()?
            .into_iter()
            .filter(|root| {
                *root != owner_root
                    && index
                        .member_crates
                        .test_import_names(scope.file, root, self.doctest)
                        .iter()
                        .any(|name| name == first)
            });
        let (Some(root), None) = (named.next(), named.next()) else {
            return None;
        };
        (self.followed_module_is_plain(&root, &[], index, syntax)
            && !self.crate_name_may_be_rebound(first, scope.file, &root, index, syntax))
        .then_some(root)
    }

    /// Whether `first`, read from `scope_file`, may name something other
    /// than the crate of that name. An `extern crate .. as first;`, a module
    /// or an import of the name in any file of the test's crate takes it
    /// from the dependency, and so may a glob import there. The crate's own
    /// root, `named_root`, may not hold a module or a rename of the name either: a
    /// glob import of the crate would bring it into the test.
    pub(super) fn crate_name_may_be_rebound(
        &self,
        first: &str,
        scope_file: &Path,
        named_root: &Path,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let roots = syntax.target_roots(index);
        let Some(test_root) = roots.root(scope_file, index) else {
            return true;
        };
        let key = (
            test_root,
            format!("followed {first} for {}", named_root.display()),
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
            .get(named_root)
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
    /// not start with `::` may start at a child module of the scope.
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
            && let Some((file, stack)) = Self::written_child_module(first, scope, index, syntax)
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

    /// Whether the module of `scope` may hold a `mod` named `segment` itself.
    pub(super) fn may_declare_child(scope: ScopeContext<'_>, segment: &str) -> bool {
        parse_clean_source_file_memoized(scope.source)
            .and_then(|parse| direct_items(&parse.tree(), scope.stack))
            .is_none_or(|items| {
                items.iter().any(|item| {
                    matches!(item, ast::Item::Module(module) if module.name().is_some_and(
                        |name| name.text().trim_start_matches("r#") == segment
                    ))
                })
            })
    }

    /// Whether the one glob import of `target` names the owner's module, or a
    /// module that hands over the owner in `further_steps` more re-exports.
    ///
    /// With one glob and no import of the name, the name in `target` is the
    /// owner or nothing. A second glob could supply the name when the first
    /// cannot see a private owner, so two globs give no answer.
    pub(super) fn sole_glob_leads_to_owner(
        &self,
        target: &ModuleScope,
        context: ScopeContext<'_>,
        owner_inline: &[String],
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
        further_steps: u8,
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
            || self.attribute_may_write_in_module(context.file, context.stack, true, index, syntax)
        {
            return false;
        }
        let Some((first, prefix)) = split_glob_prefix(&glob.path) else {
            return false;
        };
        self.resolve_written_use(&glob.path, first, &prefix, context, index, syntax, 0)
            .is_some_and(|module| {
                self.module_is_or_reaches_owner(module, owner_inline, index, syntax, further_steps)
            })
    }

    /// Whether the binding `use_path` names the owner in the owner's own
    /// module, or in a module that hands it over in `further_steps` more
    /// re-exports (#22700).
    pub(super) fn use_leads_to_owner(
        &self,
        use_path: &UsePath,
        scope: ScopeContext<'_>,
        owner_inline: &[String],
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
        further_steps: u8,
    ) -> bool {
        let Some((first, middle)) = split_binding_use(use_path, self.name) else {
            return false;
        };
        self.resolve_written_use(&use_path.path, first, &middle, scope, index, syntax, 0)
            .is_some_and(|module| {
                self.module_is_or_reaches_owner(module, owner_inline, index, syntax, further_steps)
            })
    }

    /// Each step ends at the owner's module or uses up one of
    /// `further_steps`, so a cycle of imports ends too.
    fn module_is_or_reaches_owner(
        &self,
        module: (PathBuf, Vec<String>),
        owner_inline: &[String],
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
        further_steps: u8,
    ) -> bool {
        if module.0 == *self.owner_file && module.1.as_slice() == owner_inline {
            return true;
        }
        further_steps.checked_sub(1).is_some_and(|left| {
            self.module_delivers_owner_within(module, owner_inline, index, syntax, left)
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
        let Some(nesting) = syntax.item_nesting(
            index,
            self.owner_file,
            self.name,
            self.owner_start_line,
            Some(&test.file),
            false,
        ) else {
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
            _ if self.library_root_names_owner(root, test, test_source, index, syntax) => {
                self.note_name(root);
                (!self.crate_name_may_be_rebound(root, &test.file, &owner_root, index, syntax))
                    .then(|| (owner_root.clone(), Vec::new()))
            }
            _ => {
                let scope = ScopeContext {
                    file: &test.file,
                    source: test_source,
                    stack: &[],
                };
                self.facade_crate_root(root, scope, index, syntax)
                    .map(|facade| (facade, Vec::new()))
                    .or_else(|| self.imported_module(root, test, test_source, index, syntax))
            }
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
