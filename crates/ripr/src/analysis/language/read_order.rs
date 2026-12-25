//! Which workspace files to read when the byte budget cannot cover them all
//! (#21307).
//!
//! Path order spends the budget on whatever sorts first, so on a large
//! repository the changed file itself could go unread and the change reported
//! nothing. The adapters read in path order, and only when the budget refused a
//! file read again in this order. A workspace that fits is therefore never
//! reordered.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// `files` with the changed ones first, then the tests named after a changed
/// file, then each `conftest.py` pytest loads for those files, then the rest by
/// how deep a directory they share with a changed one. A test below an unread
/// `conftest.py` proves nothing, so it is read before any other neighbour.
/// Files that tie keep their given order.
pub(super) fn nearest_to_change_first(files: &[PathBuf], changed: &[&Path]) -> Vec<PathBuf> {
    let changed_files: HashSet<&Path> = changed.iter().copied().collect();
    let changed_names: HashSet<&str> = changed
        .iter()
        .filter_map(|path| tested_name(path).or_else(|| first_name_segment(path)))
        .collect();
    let mut shared_depth: HashMap<&Path, usize> = HashMap::new();
    for path in changed {
        for directory in path.ancestors().skip(1) {
            shared_depth.insert(directory, directory.components().count());
        }
    }
    let named_after_change =
        |file: &Path| tested_name(file).is_some_and(|name| changed_names.contains(name));
    let conftest_directories: HashSet<&Path> = files
        .iter()
        .map(PathBuf::as_path)
        .filter(|file| named_after_change(file))
        .chain(changed.iter().copied())
        .flat_map(|file| file.ancestors().skip(1))
        .collect();
    let mut ordered = files.to_vec();
    ordered.sort_by_cached_key(|file| {
        let applying_conftest = file.file_name().is_some_and(|name| name == "conftest.py")
            && file
                .parent()
                .is_some_and(|directory| conftest_directories.contains(directory));
        let depth = file
            .ancestors()
            .skip(1)
            .find_map(|directory| shared_depth.get(directory))
            .copied()
            .unwrap_or(0);
        (
            !changed_files.contains(file.as_path()),
            !named_after_change(file),
            !applying_conftest,
            Reverse(depth),
        )
    });
    ordered
}

/// The module a test file is named after: `price` for `price.test.ts`,
/// `__tests__/price.ts`, `test_price.py` and `price_test.py`.
fn tested_name(path: &Path) -> Option<&str> {
    let name = first_name_segment(path)?;
    if let Some(module) = name
        .strip_prefix("test_")
        .or_else(|| name.strip_suffix("_test"))
    {
        return Some(module);
    }
    let mut markers = path.file_name()?.to_str()?.split('.').skip(1);
    let in_test_directory = path
        .parent()
        .is_some_and(|parent| parent.ends_with("__tests__"));
    let is_test = in_test_directory || markers.any(|part| matches!(part, "test" | "spec"));
    is_test.then_some(name)
}

fn first_name_segment(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()?.split('.').next()
}

#[cfg(test)]
mod tests;
