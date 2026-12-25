//! A limit on how many `crates/ripr/tests` files build as their own program
//! (#21160).
//!
//! Each such program links the whole library again, about 250 MB. 690 of them
//! came within about 9 GB of filling a merge run's disk, where the failure is
//! a linker crash that names no cause and ejects whichever PR was building.
//! The suites (#12914) removed most of them. A file in no suite is still
//! allowed, so this refuses the growth while the disk is far from full.

use std::collections::BTreeSet;

/// `ripr` integration test programs a build may link separately. With every
/// PR queued on 2026-12-25 merged there are 85, so an ordinary PR has room.
/// Raise it only with a measurement of the disk a merge run has left.
pub(crate) const LIMIT: usize = 150;

const TESTS: &str = "crates/ripr/tests/";

/// Names Cargo builds as their own program: each `tests/<name>.rs` and
/// `tests/<name>/main.rs` without a `test = false` line in the manifest.
fn separate_programs<'a>(files: &'a [String], manifest: &str) -> BTreeSet<&'a str> {
    let switched_off: BTreeSet<&str> = manifest
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#') && line.contains("test = false"))
        .filter_map(|line| line.split_once("name = \"")?.1.split_once('"'))
        .map(|(name, _)| name)
        .collect();
    files
        .iter()
        .filter_map(|file| {
            let path = file.strip_prefix(TESTS)?;
            path.strip_suffix("/main.rs")
                .or_else(|| path.strip_suffix(".rs"))
        })
        .filter(|name| !name.contains('/') && !switched_off.contains(name))
        .collect()
}

/// One violation when the count is over [`LIMIT`].
pub(crate) fn violation(files: &[String], manifest: &str) -> Option<String> {
    let count = separate_programs(files, manifest).len();
    (count > LIMIT).then(|| {
        format!(
            "{count} files in {TESTS} build as their own test program; the limit is {LIMIT}, because each one takes about 250 MB of a merge run's disk (#21160)\n  fix: add your new test files to their suite (docs/TESTING.md, \"Integration test suites\"), then run `cargo test -p ripr --test integration_suite_membership`"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{LIMIT, separate_programs, violation};

    fn files(count: usize) -> Vec<String> {
        (0..count)
            .map(|index| format!("crates/ripr/tests/case_{index}.rs"))
            .collect()
    }

    #[test]
    fn only_files_cargo_builds_separately_are_counted() {
        let files = [
            "crates/ripr/tests/alone.rs",
            "crates/ripr/tests/suite_a_b.rs",
            "crates/ripr/tests/member.rs",
            "crates/ripr/tests/commented.rs",
            "crates/ripr/tests/folder/main.rs",
            "crates/ripr/tests/common/mod.rs",
            "crates/ripr/tests/fixtures/x/main.rs",
            "crates/ripr/tests/data.json",
            "crates/ripr/src/lib.rs",
            "xtask/tests/other.rs",
        ]
        .map(str::to_string);
        let manifest = "test = [\n  { name = \"member\", path = \"tests/member.rs\", test = false },\n  # { name = \"commented\", path = \"tests/commented.rs\", test = false },\n]\n";
        assert_eq!(
            separate_programs(&files, manifest)
                .into_iter()
                .collect::<Vec<_>>(),
            ["alone", "commented", "folder", "suite_a_b"]
        );
    }

    #[test]
    fn the_limit_itself_passes_and_one_more_is_refused_with_the_fix() {
        assert_eq!(violation(&files(LIMIT), ""), None);
        let refused = violation(&files(LIMIT + 1), "").unwrap_or_default();
        assert!(refused.starts_with("151 files in"), "{refused}");
        assert!(refused.contains("the limit is 150"), "{refused}");
        assert!(
            refused.contains("add your new test files to their suite"),
            "{refused}"
        );
    }

    #[test]
    fn a_file_moved_into_a_suite_makes_room() {
        let member = "  { name = \"case_0\", path = \"tests/case_0.rs\", test = false },\n";
        assert_eq!(violation(&files(LIMIT + 1), member), None);
    }
}
