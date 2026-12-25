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
/// file, then the rest by how deep a directory they share with one. Files that
/// tie keep their given order.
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
    let mut ordered = files.to_vec();
    ordered.sort_by_cached_key(|file| {
        let named_after_change = tested_name(file).is_some_and(|name| changed_names.contains(name));
        let depth = file
            .ancestors()
            .skip(1)
            .find_map(|directory| shared_depth.get(directory))
            .copied()
            .unwrap_or(0);
        (
            !changed_files.contains(file.as_path()),
            !named_after_change,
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
mod tests {
    use super::nearest_to_change_first;
    use std::path::{Path, PathBuf};

    fn ordered(files: &[&str], changed: &[&str]) -> Vec<String> {
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        let changed: Vec<&Path> = changed.iter().map(Path::new).collect();
        nearest_to_change_first(&files, &changed)
            .iter()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect()
    }

    #[test]
    fn the_changed_file_then_its_tests_then_its_neighbours() {
        assert_eq!(
            ordered(
                &[
                    "apps/web/a.ts",
                    "packages/cart/src/index.ts",
                    "packages/cart/src/price/round.ts",
                    "packages/cart/src/price/total.ts",
                    "tests/total.api.test.ts",
                    "tests/unrelated.test.ts",
                ],
                &["packages/cart/src/price/total.ts"],
            ),
            [
                "packages/cart/src/price/total.ts",
                "tests/total.api.test.ts",
                "packages/cart/src/price/round.ts",
                "packages/cart/src/index.ts",
                "apps/web/a.ts",
                "tests/unrelated.test.ts",
            ]
        );
    }

    #[test]
    fn each_test_naming_convention_is_read_before_other_files() {
        for test in [
            "z/price.test.ts",
            "z/price.spec.tsx",
            "z/__tests__/price.ts",
            "z/test_price.py",
            "z/price_test.py",
        ] {
            assert_eq!(
                ordered(&["src/other.ts", test], &["src/price.ts"]),
                [test, "src/other.ts"],
                "{test}"
            );
        }
        // A file that only shares the name is no test of the changed module.
        assert_eq!(
            ordered(&["src/other.ts", "z/price.ts"], &["src/price.ts"]),
            ["src/other.ts", "z/price.ts"]
        );
    }

    #[test]
    fn files_equally_far_from_the_change_keep_their_order() {
        assert_eq!(
            ordered(&["b/x.ts", "a/x.ts", "c/x.ts"], &["src/price.ts"]),
            ["b/x.ts", "a/x.ts", "c/x.ts"]
        );
    }
}
