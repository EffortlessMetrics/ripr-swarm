//! #21773: a bare call of the owner in a module with several glob imports.
//!
//! Two globs that bring in different items of one name make the name
//! ambiguous (rustc E0659), so in a test that compiles one glob that brings
//! in the owner settles the call. The globs beside it may be ones ripr cannot
//! place, such as `use proptest::prelude::*;`.
//!
//! That holds only when the glob does bring the owner in: neither it nor the
//! owner may be left out by a `cfg`, and the owner must be visible in the
//! test's module. A glob skips a private item without a word, and the call
//! would then be the other glob's function.

use super::*;

/// The lint rustc reports some of these ambiguities under. Where a file sets
/// its level, the call may compile and mean either item.
const AMBIGUITY_LINT: &str = "ambiguous_glob_imports";

impl FreeOwnerBinding<'_> {
    /// Whether one of `globs`, all in `scope`, brings the owner in for sure.
    pub(super) fn one_glob_brings_the_owner_in(
        &self,
        globs: &[&UsePath],
        scope: &ModuleScope,
        context: ScopeContext<'_>,
        owner_inline: &[String],
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let (_, conditional) = partition_name_uses(&scope.conditional_uses, self.name);
        conditional.is_empty()
            && !context.source.contains(AMBIGUITY_LINT)
            && self.is_always_compiled(index)
            && globs.iter().any(|glob| {
                self.glob_delivers_owner(glob, context, owner_inline, index, syntax)
                    && self.is_visible_through(glob, context, owner_inline, index, syntax)
            })
    }

    /// Whether no `cfg` may leave the owner to another item of its name.
    pub(super) fn is_always_compiled(&self, index: &RustIndex) -> bool {
        let (file, line) = (self.owner_file, self.owner_start_line);
        indexed_item_nesting(index, file, self.name, line, false).is_some_and(|nesting| {
            // #17464: a gate every default `cargo test` build satisfies holds.
            !nesting.cfg_gated
                || index.files().get(file).is_some_and(|facts| {
                    crate::analysis::diff::function_gates_hold_by_default(
                        &facts.source,
                        self.name,
                        line,
                        index.member_crates.features_possibly_enabled(file).as_ref(),
                        index.member_crates.default_test_features(file).as_ref(),
                    )
                })
        })
    }

    /// Whether the module that `glob` names shows the owner to the test: a
    /// module around the test shows all it has, and another one a plain
    /// `pub fn` or a plain `pub use`. No `use` that carries the owner may
    /// stand under a `cfg`.
    fn is_visible_through(
        &self,
        glob: &UsePath,
        context: ScopeContext<'_>,
        owner_inline: &[String],
        index: &RustIndex,
        syntax: &OwnerPinSyntax,
    ) -> bool {
        let target = split_glob_prefix(&glob.path).and_then(|(first, prefix)| {
            self.resolve_use_prefix(first, &prefix, context, index, syntax, 1)
        });
        let Some((file, stack)) = target else {
            return false;
        };
        let Some(tree) = index
            .source_syntax
            .get(index, &file)
            .and_then(|syntax| syntax.tree())
        else {
            return false;
        };
        let around = is_of_a_module_around(&glob.path);
        let is_visible = |item: &dyn ast::HasVisibility| {
            around
                || item
                    .visibility()
                    .is_some_and(|visibility| visibility.syntax().text() == "pub")
        };
        let items = || tree.syntax().descendants();
        if file == *self.owner_file && stack.as_slice() == owner_inline {
            let named = |function: &ast::Fn| {
                function
                    .name()
                    .is_some_and(|name| strip_raw(name.text()) == strip_raw(self.name))
            };
            let mut functions = items().filter_map(ast::Fn::cast).filter(named).peekable();
            return functions.peek().is_some() && functions.all(|function| is_visible(&function));
        }
        let mut imports = items()
            .filter_map(ast::Use::cast)
            .filter(|import| {
                let paths = flattened_use_paths(&import.syntax().text().to_string());
                !partition_name_uses(&paths, self.name).0.is_empty()
            })
            .peekable();
        imports.peek().is_some()
            && imports.all(|import| {
                is_visible(&import) && !import.attrs().any(is_conditional_variant_attr)
            })
    }
}

/// Whether a glob of `path` names a module around the one it stands in, whose
/// private items it brings in too: `super::*`, `super::super::*`, `crate::*`.
fn is_of_a_module_around(path: &str) -> bool {
    let path: String = path.chars().filter(|ch| !ch.is_whitespace()).collect();
    path.strip_suffix("::*").is_some_and(|prefix| {
        prefix == "crate" || prefix.split("::").all(|segment| segment == "super")
    })
}
