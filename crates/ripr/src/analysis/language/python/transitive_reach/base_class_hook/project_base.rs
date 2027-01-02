//! A method that a base class of the project calls (#23553).
//!
//! ```python
//! class Serializer:                          # serializer.py
//!     def dumps(self, value):
//!         return self.dump_payload(value)
//!
//! class CompactMixin:                        # compact.py
//!     def dump_payload(self, value): ...     # the changed method
//!
//! class Compact(CompactMixin, Serializer):   # what the tests build
//!     pass
//! ```
//!
//! A class of one file reaches its own methods by the same-class rules. Across
//! files, classes are compared by name, and a name counts only where the file
//! imports it from the module that defines the class.

use crate::analysis::language::python::related_tests::import_source_module_matches_owner;
use crate::analysis::language::python::{PythonImport, PythonOwner};
use crate::domain::OwnerKind;
use std::collections::HashMap;

/// Classes followed up or down for one changed method.
const MAX_CLASSES: usize = 200;

type ByName<'a> = HashMap<&'a str, Vec<&'a PythonOwner>>;

/// The classes whose objects have the method `owner` and inherit a method that
/// calls it, each with the class that defines the calling method. By file and
/// line, the method's own class first.
pub(super) fn classes_run_by_a_base<'a>(
    owner: &PythonOwner,
    owners: &'a [PythonOwner],
) -> Vec<(&'a str, &'a PythonOwner)> {
    let is_method = |other: &&PythonOwner| {
        matches!(
            other.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        )
    };
    let own_class =
        |other: &PythonOwner| other.file == owner.file && other.class_path == owner.class_path;
    let callers: Vec<&PythonOwner> = owners
        .iter()
        .filter(is_method)
        .filter(|other| {
            other.name != owner.name
                && !own_class(other)
                && other.same_class_callees.contains(&owner.name)
        })
        .collect();
    if owner.owner_kind != Some(OwnerKind::Method) || callers.is_empty() {
        return Vec::new();
    }
    let mut by_name = ByName::new();
    // Each class with one name that its bases lead to.
    let mut below: Vec<(&str, &PythonOwner)> = Vec::new();
    for class in owners.iter().filter(|other| other.is_class_definition()) {
        by_name.entry(&class.name).or_default().push(class);
        for ancestor in class
            .class_facts
            .ancestors
            .iter()
            .flat_map(|names| names.iter())
        {
            below.push((ancestor, class));
        }
    }
    let Some(start) = by_name
        .get(owner.class_path.as_str())
        .and_then(|classes| classes.iter().find(|class| class.file == owner.file))
        .copied()
    else {
        return Vec::new();
    };
    // The method's class and the classes that inherit the method from it.
    let mut having = vec![start];
    let mut at = 0;
    while let Some(class) = having.get(at).copied()
        && having.len() < MAX_CLASSES
    {
        at += 1;
        for (spelled, sub) in &below {
            let sub = *sub;
            if is_base(class, sub, spelled) {
                let replaces = owners.iter().filter(is_method).any(|other| {
                    other.file == sub.file
                        && other.class_path == sub.name
                        && other.name == owner.name
                });
                if !replaces && !having.iter().any(|known| std::ptr::eq(*known, sub)) {
                    having.push(sub);
                }
            }
        }
    }
    having
        .into_iter()
        .filter_map(|class| {
            let bases = bases_of(class, &by_name);
            let caller = callers.iter().find(|caller| {
                bases
                    .iter()
                    .any(|base| base.file == caller.file && base.name == caller.class_path)
            })?;
            Some((caller.class_path.as_str(), class))
        })
        .collect()
}

/// Every class that the bases of `class` lead to.
fn bases_of<'a>(class: &'a PythonOwner, by_name: &ByName<'a>) -> Vec<&'a PythonOwner> {
    let mut found: Vec<&PythonOwner> = Vec::new();
    let mut at = class;
    let mut next = 0;
    loop {
        for spelled in at
            .class_facts
            .ancestors
            .iter()
            .flat_map(|names| names.iter())
        {
            let real = imported_as(at, spelled).map_or(spelled.as_str(), |it| &it.imported);
            for base in by_name.get(real).into_iter().flatten().copied() {
                if is_base(base, at, spelled)
                    && !std::ptr::eq(base, class)
                    && !found.iter().any(|known| std::ptr::eq(*known, base))
                {
                    found.push(base);
                }
            }
        }
        match found.get(next) {
            Some(base) if found.len() < MAX_CLASSES => at = base,
            _ => return found,
        }
        next += 1;
    }
}

/// Whether the name `spelled`, a base in the file of `class`, is the class
/// `base`: defined in that file, or imported from the module of `base`.
fn is_base(base: &PythonOwner, class: &PythonOwner, spelled: &str) -> bool {
    match imported_as(class, spelled) {
        Some(import) => {
            import.imported == base.name
                && import_source_module_matches_owner(import, base, &class.file)
        }
        None if spelled != base.name => false,
        None if base.file == class.file => true,
        // `class E(encoders.Base)`: the file imports the module by a name.
        None => class.imports.iter().any(|import| {
            let as_member = PythonImport {
                imported: base.name.clone(),
                alias: base.name.clone(),
                source_module: match import.source_module.as_str() {
                    "" => import.imported.clone(),
                    source => format!("{source}.{}", import.imported),
                },
            };
            import_source_module_matches_owner(&as_member, base, &class.file)
        }),
    }
}

/// The `from M import Y` that binds `spelled` in the file of `class`.
fn imported_as<'a>(class: &'a PythonOwner, spelled: &str) -> Option<&'a PythonImport> {
    class
        .imports
        .iter()
        .find(|import| import.alias == spelled && !import.source_module.is_empty())
}

#[cfg(test)]
mod tests;
