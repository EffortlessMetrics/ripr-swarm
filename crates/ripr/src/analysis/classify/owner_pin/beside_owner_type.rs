//! #17892: `T::name(..)` from a test in the file that declares `T`.
//!
//! The #6617 rule admits an associated call only from a test at its file's
//! top level that imports the owner's type with `use <krate>::T;`. The usual
//! unit-test layout is neither: the test sits in `mod tests { use super::*; }`
//! beside the type, so an exact assertion on `T::name(..)` there never pinned
//! the owner's return value.
//!
//! The owner-side gate already made `T` the one workspace type of that name.
//! This route adds the test side for the owner's own file. The bare word `T`
//! in the test names that type when all of these hold:
//!
//! - the file spells exactly one `struct`, `enum` or `union` of the name, no
//!   `trait` or `mod` of it, no `type` alias of it and no rename to it;
//! - that one declaration is a module-level item (never inside a body);
//! - the test's module is the declaring module with no `use` binding the
//!   name, or a direct inline child of it that takes the name through a
//!   `use super::*;` glob or one plain `use super::T;`, or the file root
//!   of a child module whose top-level import is verified by
//!   [`parent_declared_type::ancestor_supplying_type`];
//! - no module-level macro invocation or definition in the test's module
//!   mentions the name (it may emit a declaration ripr does not read).
//! - the declaring module has no `use` binding the name, the test's module
//!   has no `cfg`-conditional glob or binding of it, and the test's `fn` is
//!   not nested in another `fn`.
//!
//! An explicit item beats every glob and the prelude, and a second glob that
//! delivered another `T` would make the name ambiguous, which does not
//! compile. Anything else keeps the #6617 refusal. The body checks of #6617
//! (a macro argument naming the type, a nested `use`, a body-level item of
//! the name) stay with the caller.
//!
//! Static evidence only: this places a name, it does not run the test.

use super::*;

impl OwnerReturnPin {
    /// Whether the test's bare `type_name` is the owner's own type because
    /// the test sits beside its declaration in the owner's file.
    pub(super) fn associated_type_beside_owner(
        &self,
        type_name: &str,
        test: &TestSummary,
        test_source: &str,
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        if test.file != self.owner_file
            || index.doctest_source(test).is_some()
            || index.proptest_singleton_value(test).is_some()
        {
            return false;
        }
        let Some(scopes) = syntax.file_scopes(index, &test.file) else {
            return false;
        };
        let (declaring, ancestor_supplied) =
            match declaring_module(type_name, test_source, index, &test.file) {
                // The declaring module itself must not also import the name: under
                // another cfg that import could be what a child's glob delivers.
                Some(declaring) => {
                    let declaring_binds = scopes
                        .scopes
                        .iter()
                        .filter(|scope| scope.stack == declaring)
                        .any(|scope| !partition_name_uses(&scope.uses, type_name).0.is_empty());
                    if declaring_binds {
                        return false;
                    }
                    (declaring, false)
                }
                // #21297: the file's root takes the name from the ancestor module
                // that declares it, so a child of the root reads the same type
                // through its glob as it would beside the declaration.
                None => {
                    let Some(_) =
                        parent_declared_type::ancestor_supplying_type(index, &test.file, type_name)
                    else {
                        return false;
                    };
                    (Vec::new(), true)
                }
            };
        !scopes.test_sits_in_another_fn(test_source, test)
            && scopes
                .scope_of_test(test_source, test)
                .is_some_and(|scope| {
                    scope_takes_type(scope, type_name, &declaring, ancestor_supplied)
                        && !conditional_use_may_bind(scope, type_name, index, &test.file)
                })
    }
}

impl FileScopes {
    /// Whether the test's `fn` is nested in another `fn`, whose body may
    /// hold a `use` or item the module scope does not show. A test with no
    /// one matching `fn` node (macro-generated, duplicated) answers `true`.
    pub(super) fn test_sits_in_another_fn(&self, source: &str, test: &TestSummary) -> bool {
        let wanted = strip_raw(&test.name);
        let line_of = |offset: u32| {
            source
                .get(..offset as usize)
                .map(|prefix| prefix.matches('\n').count() + 1)
        };
        let mut found = self.fns.iter().filter(|func| {
            func.name == wanted
                && line_of(func.start).is_some_and(|start| start <= test.end_line)
                && line_of(func.end).is_some_and(|end| test.start_line <= end)
        });
        let (Some(own), None) = (found.next(), found.next()) else {
            return true;
        };
        self.fns.iter().any(|func| {
            func.start <= own.start
                && own.end <= func.end
                && (func.start, func.end) != (own.start, own.end)
        })
    }
}

/// The inline-module stack of the one module-level `struct`, `enum` or
/// `union` named `type_name` in `file`, or `None` when the file's text does
/// not settle that the name is that one type.
fn declaring_module(
    type_name: &str,
    source: &str,
    index: &RustIndex,
    file: &Path,
) -> Option<Vec<String>> {
    if file_renames_to(source, type_name) || file_aliases_type(source, type_name) {
        return None;
    }
    let masked = mask_comments_and_strings(source);
    let spelled = |keyword: &str| {
        whole_word_offsets(&masked, keyword)
            .into_iter()
            .filter(|offset| {
                starts_with_word(masked[offset + keyword.len()..].trim_start(), type_name)
            })
            .count()
    };
    if spelled("struct") + spelled("enum") + spelled("union") != 1
        || spelled("trait") + spelled("mod") != 0
    {
        return None;
    }
    let tree = index.source_syntax.get(index, file)?.tree()?;
    let mut declarations = tree.syntax().descendants().filter(|node| {
        let name = ast::Struct::cast(node.clone())
            .and_then(|item| item.name())
            .or_else(|| ast::Enum::cast(node.clone()).and_then(|item| item.name()))
            .or_else(|| ast::Union::cast(node.clone()).and_then(|item| item.name()));
        name.is_some_and(|name| {
            let text = name.text().to_string();
            strip_raw(&text) == type_name
        })
    });
    let (Some(declaration), None) = (declarations.next(), declarations.next()) else {
        return None;
    };
    let mut stack = Vec::new();
    for ancestor in declaration.ancestors().skip(1) {
        if ast::SourceFile::can_cast(ancestor.kind()) || ast::ItemList::can_cast(ancestor.kind()) {
            continue;
        }
        let module = ast::Module::cast(ancestor)?;
        let text = module.name()?.text().to_string();
        stack.push(strip_raw(&text).to_string());
    }
    stack.reverse();
    Some(stack)
}

/// Whether a test in `scope` reads the bare `type_name` as the type that
/// the module `declaring` declares, or the ancestor verified by
/// [`parent_declared_type::ancestor_supplying_type`] when `ancestor_supplied`.
fn scope_takes_type(
    scope: &ModuleScope,
    type_name: &str,
    declaring: &[String],
    ancestor_supplied: bool,
) -> bool {
    let mentions =
        |text: &String| contains_as_whole_word(&mask_comments_and_strings(text), type_name);
    if scope.macro_args.iter().any(|(_, text)| mentions(text))
        || scope.macro_defs.iter().any(mentions)
    {
        return false;
    }
    let (bindings, globs) = partition_name_uses(&scope.uses, type_name);
    if scope.stack == declaring {
        // #22255: a test at the file root of a child module reads the owner's
        // type through the verified ancestor import `ancestor_supplying_type`
        // already checked at file scope.
        if declaring.is_empty() && ancestor_supplied {
            return true;
        }
        return bindings.is_empty();
    }
    let Some((_, parent)) = scope.stack.split_last() else {
        return false;
    };
    if parent != declaring {
        return false;
    }
    match bindings.as_slice() {
        [] => globs.iter().any(|glob| compact(&glob.path) == "super::*"),
        [only] => only.alias.is_none() && compact(&only.path) == format!("super::{type_name}"),
        _ => false,
    }
}

/// Whether a `cfg`-conditional `use` directly in the test's module is a
/// glob or names `type_name`. Such an import may be absent from the build
/// that runs the test, and the name then comes from wherever else it can.
/// An unreadable file answers `true`.
pub(super) fn conditional_use_may_bind(
    scope: &ModuleScope,
    type_name: &str,
    index: &RustIndex,
    file: &Path,
) -> bool {
    let Some(tree) = index
        .source_syntax
        .get(index, file)
        .and_then(|syntax| syntax.tree())
    else {
        return true;
    };
    tree.syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .filter(|item| {
            // Directly in this scope: the file top, or this module's list.
            let holder = item.syntax().parent().and_then(|list| {
                if ast::SourceFile::can_cast(list.kind()) {
                    Some(0)
                } else {
                    list.parent()
                        .filter(|module| ast::Module::can_cast(module.kind()))
                        .map(|module| u32::from(module.text_range().start()))
                }
            });
            holder == Some(scope.start)
        })
        .filter(|item| {
            item.attrs()
                .any(|attr| matches!(attr.simple_name().as_deref(), Some("cfg" | "cfg_attr")))
        })
        .any(|item| {
            let imports = flattened_use_paths(&item.syntax().text().to_string());
            let (bindings, globs) = partition_name_uses(&imports, type_name);
            imports.is_empty() || !bindings.is_empty() || !globs.is_empty()
        })
}

/// `path` without whitespace.
pub(super) fn compact(path: &str) -> String {
    path.chars().filter(|ch| !ch.is_whitespace()).collect()
}
