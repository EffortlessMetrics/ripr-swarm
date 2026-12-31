//! Resolve an exact stale expectation through the class's defining module
//! (#13753). A second spelling of the old class must not erase a direct
//! pin. This reader never grants an exposure credit.

use super::{
    Expr, Mod, ModuleBindingFacts, PythonOwner, PythonTest, builtin_chain,
    import_source_module_matches_owner, mentions_identifier, mentions_reflection, names_may_differ,
    owner_defining_modules_for, owner_scope_leaves_unbound, parse_module_result,
    plain_class_import, stable_test_bindings,
};

fn owner_import<'a>(test: &'a PythonTest, owner: &PythonOwner) -> Option<&'a str> {
    let entry = plain_class_import(&test.imports, &owner.name)?;
    (owner_defining_modules_for(owner, &test.file).contains(&entry.source_module)
        && import_source_module_matches_owner(entry, owner, &test.file))
    .then_some(entry.source_module.as_str())
}

/// In a mixed set of pins, an unaliased class must refer to the same
/// definition as the alias. An identically named import from a different
/// module may even be a broad exception. The plain reader already checks
/// builtin names for rebinding.
pub(super) fn same_plain_class(test: &PythonTest, owner: &PythonOwner, old: &str) -> bool {
    builtin_chain(old).is_some()
        || plain_class_import(&test.imports, old)
            .is_some_and(|class| owner_import(test, owner) == Some(class.source_module.as_str()))
}

/// A single `from M import Old as Alias` or a module receiver `m.Old`.
/// A tuple that was unreadable under the plain-name rule stays unreadable.
pub(super) fn resolves(
    expected: &Expr,
    test: &PythonTest,
    owner: &PythonOwner,
    module: &PythonOwner,
    old: &str,
    new: &str,
) -> bool {
    let (alias, receiver) = match expected {
        Expr::Name(name) => (name.id.as_str(), false),
        Expr::Attribute(attr) if attr.attr.as_str() == old => {
            let Expr::Name(name) = attr.value.as_ref() else {
                return false;
            };
            (name.id.as_str(), true)
        }
        _ => return false,
    };
    let bindings = &test.constant_rebinding;
    let Some(owner_module) = owner_import(test, owner) else {
        return false;
    };
    if !stable_test_bindings(test, owner, old, new)
        || bindings.rebinds(alias)
        || bindings.assigns_attribute(alias)
        || bindings
            .outside_test_names
            .as_ref()
            .is_none_or(|names| names.iter().any(|name| name == alias))
        || module.foreign_writes.may_rebind(alias, &owner.file)
    {
        return false;
    }
    let mut imports = test.imports.iter().filter(|import| import.alias == alias);
    let (Some(binding), None) = (imports.next(), imports.next()) else {
        return false;
    };
    let class_module = if builtin_chain(old).is_some() {
        "builtins"
    } else {
        owner_module
    };
    if !receiver {
        return binding.source_module == class_module && binding.imported == old;
    }
    // A package attribute may be replaced after the module was loaded.
    let path = if binding.source_module.is_empty() {
        binding.imported.clone()
    } else {
        format!("{}.{}", binding.source_module, binding.imported)
    };
    path == class_module
        && path.split('.').all(|part| {
            !bindings.assigns_attribute(part)
                && !module.foreign_writes.may_rebind(part, &owner.file)
        })
}

/// The normal hierarchy check establishes that both classes resolve and
/// the new one is outside the old one's subtree. Verify the binding roots
/// once for the entire set of imported expectations.
pub(super) fn classes_intact(
    source: &str,
    owner: &PythonOwner,
    module: &PythonOwner,
    old: &str,
    new: &str,
) -> bool {
    let Ok(Mod::Module(body)) = parse_module_result(&owner.file, source) else {
        return false;
    };
    let facts = ModuleBindingFacts::of(source, &body.body);
    let foreign = &module.foreign_writes;
    owner.name == owner.qualified_name
        && owner.decorators.is_empty()
        && facts.bound_once(&owner.name)
        && facts.unbound(old) == builtin_chain(old).is_some()
        && owner_scope_leaves_unbound(Some(source), owner, &[old, new])
        && !facts.assigns_dunder()
        && !mentions_identifier(source, "__builtins__")
        && !mentions_reflection(source)
        && !names_may_differ(source)
        && !foreign.reflection_elsewhere()
        && !foreign.names_may_differ_elsewhere()
        && !foreign.writes_dunder()
        && !foreign.may_replace_reader_code()
        && [old, new, &owner.name, "pytest", "raises"]
            .iter()
            .all(|name| !foreign.may_rebind(name, &owner.file))
}
