//! Which test an unresolved package import is reported for (#23012).

use std::path::Path;

use super::{TypeScriptOwner, TypeScriptTest};

/// `tests`, with those first that import the owner's name through a specifier
/// naming the owner's file or one of its folders: for
/// `src/ui-solid-dom/Table.tsx`, `lib/ui-solid-dom` comes before the
/// `lib/ui-react-dom` of a sibling that exports the same name. The order is
/// kept otherwise.
pub(super) fn closest_import_first<'t>(
    owner: &TypeScriptOwner,
    tests: &'t [TypeScriptTest],
) -> impl Iterator<Item = &'t TypeScriptTest> {
    let (near, far): (Vec<_>, Vec<_>) = tests.iter().partition(|test| {
        test.imports_in_file.iter().any(|import| {
            let name = match import.imported.as_deref() {
                Some("default") => &import.local,
                Some(name) => name,
                None => return false,
            };
            name == owner.name && names_a_part_of(&import.source, &owner.file)
        })
    });
    near.into_iter().chain(far)
}

/// Whether the last segment of `specifier` is the stem of `file` or a folder
/// it lies in.
fn names_a_part_of(specifier: &str, file: &Path) -> bool {
    let entry = specifier.rsplit('/').next().unwrap_or(specifier);
    !entry.is_empty()
        && (file.file_stem().is_some_and(|stem| stem == entry)
            || file
                .parent()
                .is_some_and(|folders| folders.iter().any(|folder| folder == entry)))
}
