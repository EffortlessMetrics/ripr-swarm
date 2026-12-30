//! Two layout rules for `ripr` test files that need no build (#21160).
//!
//! The merge-ready preflight runs them, so a PR that breaks one is refused in
//! minutes instead of failing in the merge queue, where every run behind it
//! starts again.

use std::collections::BTreeSet;
use std::path::Path;

const PACKAGE: &str = "crates/ripr/";

/// `ripr` integration test programs a build may link separately. Each links
/// the whole library again, about 250 MB; 690 of them came within about 9 GB
/// of filling a merge run's disk, where the failure is a linker crash that
/// names no cause. With every PR queued on 2026-12-26 merged there are 158: a
/// branch written before the suites existed adds its file as a program.
/// Raise this only with a measurement of the disk a merge run has left. The
/// first run with the suites (51978335558) left 94 GB free with 77 programs,
/// so 250 of them still leave about 50 GB.
pub const SEPARATE_TEST_PROGRAM_LIMIT: usize = 250;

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
            let path = file.strip_prefix(PACKAGE)?.strip_prefix("tests/")?;
            path.strip_suffix("/main.rs")
                .or_else(|| path.strip_suffix(".rs"))
        })
        .filter(|name| !name.contains('/') && !switched_off.contains(name))
        .collect()
}

/// One violation when more than [`SEPARATE_TEST_PROGRAM_LIMIT`] test files
/// build as their own program.
pub fn separate_program_violation(files: &[String], manifest: &str) -> Option<String> {
    let count = separate_programs(files, manifest).len();
    (count > SEPARATE_TEST_PROGRAM_LIMIT).then(|| {
        format!(
            "{count} files in {PACKAGE}tests/ build as their own test program; the limit is {SEPARATE_TEST_PROGRAM_LIMIT}, because each one takes about 250 MB of a merge run's disk (#21160)\n  fix: add your new test files to their suite (docs/TESTING.md, \"Integration test suites\"), then run `cargo test -p ripr --test integration_suite_membership`"
        )
    })
}

fn is_test_path(path: &str) -> bool {
    path.split('/')
        .any(|part| matches!(part, "tests" | "tests.rs" | "testing") || is_test_name(part))
}

fn is_test_name(part: &str) -> bool {
    part.strip_suffix(".rs").unwrap_or(part).ends_with("_tests")
}

/// Whether a `cfg` condition without spaces can only hold in a test build.
/// `feature = "x"`, `not(test)` and `any(test, unix)` also hold in the
/// published crate.
fn needs_test(condition: &str) -> bool {
    let inner = |name: &str| {
        let list = condition.strip_prefix(name)?.strip_prefix('(')?;
        Some(top_level_parts(list.strip_suffix(')')?))
    };
    if let Some(parts) = inner("all") {
        return parts.into_iter().any(needs_test);
    }
    if let Some(parts) = inner("any") {
        return !parts.is_empty() && parts.into_iter().all(needs_test);
    }
    condition == "test"
}

/// The parts of a `cfg` list, split at the commas outside nested lists.
fn top_level_parts(list: &str) -> Vec<&str> {
    let mut depth = 0_usize;
    list.split(|character| {
        match character {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        character == ',' && depth == 0
    })
    .filter(|part| !part.is_empty())
    .collect()
}

/// Whether `text` holds a `cfg` attribute, opened by `opening`, that only a
/// test build satisfies.
fn has_test_cfg(text: &str, opening: &str) -> bool {
    let compact: String = text.split_whitespace().collect();
    compact.split(opening).skip(1).any(|rest| {
        rest.split_once(")]")
            .is_some_and(|(condition, _)| needs_test(condition))
    })
}

/// The names of `mod <name>_tests;` lines in `source` that a build without
/// tests compiles too.
fn unguarded_test_named_modules(source: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut guarded = false;
    let mut attribute = String::new();
    for line in source.lines().map(str::trim) {
        if !attribute.is_empty() || line.starts_with("#[") {
            attribute.push_str(line);
            // rustfmt spreads a long condition over several lines.
            if line.contains(']') {
                guarded |= has_test_cfg(&attribute, "#[cfg(");
                attribute.clear();
            }
            continue;
        }
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let name = line
            .strip_suffix(';')
            .and_then(|line| line.rsplit_once("mod "))
            .filter(|(before, _)| before.is_empty() || before.starts_with("pub"))
            .map(|(_, name)| name);
        if let Some(name) = name.filter(|name| name.ends_with("_tests") && !guarded) {
            found.push(name);
        }
        guarded = false;
    }
    found
}

/// Production modules whose file the package leaves out because it is named
/// like a test. `check-package-content` reads the real package and stays the
/// authority; this finds its commonest failure without building anything.
fn unpackaged_modules(
    files: &[String],
    manifest: &str,
    read: impl Fn(&str) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    let tracked: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    let packaged = |path: &str| manifest.contains(&format!("\"{path}\""));
    let mut violations = Vec::new();
    for file in files.iter().filter(|file| file.ends_with(".rs")) {
        let Some(path) = file
            .strip_prefix(PACKAGE)
            .filter(|path| path.starts_with("src/") && (!is_test_path(path) || packaged(path)))
        else {
            continue;
        };
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let children = match name {
            "lib.rs" | "main.rs" | "mod.rs" => folder.to_string(),
            _ => format!("{folder}/{}", name.trim_end_matches(".rs")),
        };
        for module in unguarded_test_named_modules(&read(file)?) {
            for child in [
                format!("{children}/{module}.rs"),
                format!("{children}/{module}/mod.rs"),
            ] {
                let tracked_child = format!("{PACKAGE}{child}");
                if tracked.contains(tracked_child.as_str())
                    && !packaged(&child)
                    && !has_test_cfg(&read(&tracked_child)?, "#![cfg(")
                {
                    violations.push(format!(
                        "{tracked_child} is used by production code ({file}), but the package leaves out files named like tests, so the published crate would not compile\n  fix: rename the module so that it does not end in `_tests`"
                    ));
                }
            }
        }
    }
    Ok(violations)
}

fn tracked_package_files() -> Result<Vec<String>, String> {
    let output = std::process::Command::new("git")
        .args(["ls-files", "-z", "--", PACKAGE])
        .output()
        .map_err(|error| format!("git ls-files: {error}"))?;
    if !output.status.success() {
        return Err(format!("git ls-files failed with {}", output.status));
    }
    String::from_utf8(output.stdout)
        .map(|names| {
            names
                .split_terminator('\0')
                .filter(|name| Path::new(name).is_file())
                .map(str::to_owned)
                .collect()
        })
        .map_err(|error| format!("git ls-files: {error}"))
}

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|error| format!("read {path}: {error}"))
}

/// Both rules on the current checkout.
pub fn check() -> Result<(), String> {
    let files = tracked_package_files()?;
    let manifest = read(&format!("{PACKAGE}Cargo.toml"))?;
    let mut violations = unpackaged_modules(&files, &manifest, read)?;
    violations.extend(separate_program_violation(&files, &manifest));
    if violations.is_empty() {
        println!(
            "test file layout: pass ({} of at most {SEPARATE_TEST_PROGRAM_LIMIT} separate ripr test programs)",
            separate_programs(&files, &manifest).len()
        );
        return Ok(());
    }
    Err(format!("test file layout:\n{}", violations.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_files(count: usize) -> Vec<String> {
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
        assert_eq!(separate_program_violation(&test_files(250), ""), None);
        let refused = separate_program_violation(&test_files(251), "").unwrap_or_default();
        assert!(refused.starts_with("251 files in"), "{refused}");
        assert!(refused.contains("the limit is 250"), "{refused}");
        assert!(
            refused.contains("add your new test files to their suite"),
            "{refused}"
        );
        let member = "  { name = \"case_0\", path = \"tests/case_0.rs\", test = false },\n";
        assert_eq!(separate_program_violation(&test_files(251), member), None);
    }

    fn unpackaged(parent: &str, child: &str, manifest: &str) -> Result<Vec<String>, String> {
        let files = [
            "crates/ripr/src/app/check.rs",
            "crates/ripr/src/app/check/added_tests.rs",
        ]
        .map(str::to_string);
        unpackaged_modules(&files, manifest, |path| {
            Ok(if path.ends_with("check.rs") {
                parent
            } else {
                child
            }
            .to_string())
        })
    }

    /// The shape that would have failed batch #21188 in the queue.
    #[test]
    fn a_production_module_named_like_a_test_is_refused() -> Result<(), String> {
        for parent in [
            "//! Doc.\n\nmod added_tests;\nuse added_tests::AddedTests;\n",
            "#[cfg(test)]\nmod tests;\n\npub(crate) mod added_tests;\n",
            "#[path = \"check/added_tests.rs\"]\nmod added_tests;\n",
            "#[cfg(feature = \"lang-rust\")]\nmod added_tests;\n",
            "#[cfg(not(test))]\nmod added_tests;\n",
            "#[cfg(any(test, unix))]\nmod added_tests;\n",
            "#[cfg(all(\n    unix,\n    feature = \"lang-python\"\n))]\nmod added_tests;\n",
        ] {
            let found = unpackaged(parent, "pub struct AddedTests;\n", "")?;
            assert_eq!(found.len(), 1, "{parent}");
            assert!(
                found[0].starts_with("crates/ripr/src/app/check/added_tests.rs is used by"),
                "{found:?}"
            );
        }
        let feature_only = "#![cfg(feature = \"lang-rust\")]\n";
        assert_eq!(unpackaged("mod added_tests;\n", feature_only, "")?.len(), 1);
        Ok(())
    }

    #[test]
    fn test_only_and_packaged_modules_are_left_alone() -> Result<(), String> {
        let plain = "mod added_tests;\n";
        for (parent, child, manifest) in [
            ("#[cfg(test)]\nmod added_tests;\n", "", ""),
            (
                "#[cfg(test)]\n// why\n#[path = \"x\"]\nmod added_tests;\n",
                "",
                "",
            ),
            (
                "#[cfg(all(\n    test,\n    any(unix, windows),\n))]\nmod added_tests;\n",
                "",
                "",
            ),
            (
                "#[cfg(any(all(unix, test), test))]\nmod added_tests;\n",
                "",
                "",
            ),
            ("// mod added_tests;\nlet mod_tests;\n", "", ""),
            (plain, "#![cfg(test)]\n", ""),
            (plain, "#![cfg(all(test, unix))]\n", ""),
            (plain, "", "  \"src/app/check/added_tests.rs\",\n"),
        ] {
            assert_eq!(
                unpackaged(parent, child, manifest)?,
                Vec::<String>::new(),
                "{parent}"
            );
        }
        Ok(())
    }
}
