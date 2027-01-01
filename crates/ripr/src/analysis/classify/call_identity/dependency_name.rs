//! Whether a test's scopes settle a call of a free function's name on one of
//! its crate's dependencies (#22638).
//!
//! `use a::f; f(1)` calls the `f` of the dependency `a`, whatever else in the
//! test's own crate is named `f`: an import wins over every glob, and a second
//! item or import of the name in the same scope does not compile. Only
//! something nearer to the call can take the name.

use super::{
    CallTarget, NameScopes, call_qualifiers, member_rebound, owner_or_solo_call_identity,
    package_key_in, test_name_scopes, unraw_identifier,
};
use crate::analysis::facts::FunctionContainer;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::UseBinding;
use std::collections::BTreeSet;

/// Whether every call of the free function `owner`'s name in `test`, and there
/// is one, can only mean the function of that name in one of `dependencies`,
/// the names under which the test's crate depends on the owner's. A call does
/// when it settles on the owner, is spelled `dependency::name(..)`, or is a
/// bare call of a name the test's scopes import from the dependency.
pub(in crate::analysis::classify) fn test_calls_the_dependencys_item(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    dependencies: &BTreeSet<String>,
) -> bool {
    if owner.item.container != FunctionContainer::Free {
        return false;
    }
    let qualifiers = call_qualifiers(&test.body, &owner.name);
    if qualifiers.is_empty() {
        return false;
    }
    let identity = owner_or_solo_call_identity(index, owner);
    // `use dependency::..::name;` says which crate the item is in, not which
    // of two functions of that crate it is.
    let scopes = owner_is_its_packages_only(index, owner)
        .then(|| test_name_scopes(index, test))
        .flatten();
    qualifiers.into_iter().all(|qualifier| {
        let Some(qualifier) = qualifier else {
            return false;
        };
        let target = identity.as_ref().map_or(CallTarget::Unsettled, |identity| {
            identity.resolve_call(test, index, &qualifier)
        });
        match target {
            CallTarget::Owner => true,
            CallTarget::Other => false,
            CallTarget::Unsettled => {
                scopes
                    .as_ref()
                    .is_some_and(|scopes| match qualifier.as_slice() {
                        [] => bare_name_is_imported_from(
                            scopes,
                            unraw_identifier(&owner.name),
                            dependencies,
                        ),
                        [krate] => dependencies.contains(krate) && names_the_crate(scopes, krate),
                        _ => false,
                    })
            }
        }
    })
}

/// [`test_calls_the_dependencys_item`] with the names the manifests give the
/// owner's library in the test's package.
pub(in crate::analysis) fn test_calls_the_owner_in_its_dependency(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
) -> bool {
    let Some(root) =
        crate::analysis::classify::owner_pin::target_root(&owner.file, index, &Default::default())
    else {
        return false;
    };
    let names = index
        .member_crates
        .import_names(&test.file, &root)
        .into_iter()
        .collect();
    test_calls_the_dependencys_item(index, test, owner, &names)
}

/// Whether the owner's package indexes no other function of its name.
fn owner_is_its_packages_only(index: &RustIndex, owner: &FunctionSummary) -> bool {
    let package = package_key_in(index, &owner.file);
    index
        .functions()
        .iter()
        .filter(|function| {
            function.name == owner.name && package_key_in(index, &function.file) == package
        })
        .count()
        == 1
}

/// Whether the nearest scope that may bind the bare `name` does so only by
/// unconditional imports `use dependency::..::name;`.
fn bare_name_is_imported_from(
    scopes: &NameScopes,
    name: &str,
    dependencies: &BTreeSet<String>,
) -> bool {
    for scope in &scopes.scopes {
        if scope.block_binds(name)
            || scope.block_value_bound.contains(name)
            || scope.macro_may_bind(name)
            || scope.local_bindings.contains_key(name)
            || scope.defines.contains(name)
        {
            return false;
        }
        let mut imports = scope
            .imports
            .iter()
            .filter(|import| import.bound == name)
            .peekable();
        if imports.peek().is_some() {
            return imports.all(|import| {
                !import.conditional
                    && matches!(
                        &import.binding,
                        UseBinding::Path(path) if path.len() > 1
                            && path.first().is_some_and(|krate| {
                                dependencies.contains(krate) && names_the_crate(scopes, krate)
                            })
                    )
            });
        }
        if scope.fn_body {
            if !scope.globs.is_empty() {
                return false;
            }
            continue;
        }
        // A module inherits nothing from the one around it except through
        // `use super::*;`, and any other glob may supply the name first.
        let inherits = !scope.globs.is_empty()
            && scope.globs.iter().all(|glob| {
                glob.as_deref()
                    .is_some_and(|path| path.len() == 1 && path[0] == "super")
            });
        if !inherits {
            return false;
        }
    }
    false
}

/// Whether no scope around the test gives the crate name `krate` another
/// meaning.
fn names_the_crate(scopes: &NameScopes, krate: &str) -> bool {
    scopes
        .scopes
        .iter()
        .all(|scope| !member_rebound(scope, krate) && !scope.macro_may_bind(krate))
}
