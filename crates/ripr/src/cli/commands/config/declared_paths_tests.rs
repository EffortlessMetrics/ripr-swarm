#![cfg(not(ripr_lib_test_skip = "cli"))]
//! #15495: `config validate` fails when an exact-path key names no file.

use super::validate_config;
use crate::config::CONFIG_FILE_NAME;
use std::fs;
use std::path::{Path, PathBuf};

const ALL_KEYS: &str = "[analysis]\nproduction_like_targets = [\"tests/support.rs\"]\n\n[[analysis.test_harnesses]]\nregistration_id = \"h1\"\ntarget = \"tests/harness.rs\"\nkind = \"custom_harness\"\nadapter = \"libtest_mimic_v1\"\nmarker = \"libtest_mimic\"\n\n[languages.rust]\nhandwritten_files = [\"src/gen/handwritten.rs\"]\n";

const DECLARED: [&str; 3] = [
    "tests/support.rs",
    "tests/harness.rs",
    "src/gen/handwritten.rs",
];

fn workspace(label: &str) -> Result<PathBuf, String> {
    let suffix = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-config-paths-{label}-{suffix}"));
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(root)
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, text).map_err(|error| error.to_string())
}

#[test]
fn present_declared_files_pass() -> Result<(), String> {
    let root = workspace("present")?;
    write(&root, CONFIG_FILE_NAME, ALL_KEYS)?;
    for file in DECLARED {
        write(&root, file, "")?;
    }
    let result = validate_config(&root);
    let _ = fs::remove_dir_all(&root);
    let output = result?;
    if !output.starts_with("✓ ripr.toml valid") {
        return Err(format!("unexpected output: {output}"));
    }
    Ok(())
}

#[test]
fn every_missing_declared_file_is_named_with_its_key() -> Result<(), String> {
    let root = workspace("missing")?;
    write(&root, CONFIG_FILE_NAME, ALL_KEYS)?;
    let result = validate_config(&root);
    let _ = fs::remove_dir_all(&root);
    let error = result.err().ok_or("missing declared files must fail")?;
    for expected in [
        "ripr.toml names 3 paths that are not a file under",
        "- analysis.production_like_targets: `tests/support.rs`",
        "- analysis.test_harnesses[0].target: `tests/harness.rs`",
        "- languages.rust.handwritten_files: `src/gen/handwritten.rs`",
        "Create the file, fix the path, or remove the entry.",
    ] {
        if !error.contains(expected) {
            return Err(format!("missing `{expected}` in: {error}"));
        }
    }
    Ok(())
}

#[test]
fn one_missing_file_among_present_ones_is_the_only_one_named() -> Result<(), String> {
    let root = workspace("one-missing")?;
    write(&root, CONFIG_FILE_NAME, ALL_KEYS)?;
    write(&root, "tests/support.rs", "")?;
    write(&root, "src/gen/handwritten.rs", "")?;
    let result = validate_config(&root);
    let _ = fs::remove_dir_all(&root);
    let error = result.err().ok_or("one missing declared file must fail")?;
    let named = error.contains("ripr.toml names 1 path that is not a file under")
        && error.contains("`tests/harness.rs`");
    let present_named =
        error.contains("`tests/support.rs`") || error.contains("`src/gen/handwritten.rs`");
    if !named || present_named {
        return Err(format!("unexpected error: {error}"));
    }
    Ok(())
}

#[test]
fn a_directory_at_a_declared_path_counts_as_missing() -> Result<(), String> {
    let root = workspace("directory")?;
    write(&root, CONFIG_FILE_NAME, ALL_KEYS)?;
    write(&root, "tests/support.rs", "")?;
    write(&root, "src/gen/handwritten.rs", "")?;
    fs::create_dir_all(root.join("tests/harness.rs")).map_err(|error| error.to_string())?;
    let result = validate_config(&root);
    let _ = fs::remove_dir_all(&root);
    let error = result.err().ok_or("a directory is not a declared file")?;
    if !error.contains("- analysis.test_harnesses[0].target: `tests/harness.rs`") {
        return Err(format!("unexpected error: {error}"));
    }
    Ok(())
}

#[test]
fn configs_without_declared_paths_stay_valid() -> Result<(), String> {
    let root = workspace("none")?;
    write(&root, CONFIG_FILE_NAME, "[analysis]\nmode = \"fast\"\n")?;
    let result = validate_config(&root);
    let _ = fs::remove_dir_all(&root);
    result.map(|_| ())
}

#[test]
fn preview_language_keys_and_later_harnesses_are_named() -> Result<(), String> {
    let root = workspace("preview")?;
    write(
        &root,
        CONFIG_FILE_NAME,
        "[[analysis.test_harnesses]]\nregistration_id = \"h1\"\ntarget = \"tests/one.rs\"\nkind = \"custom_harness\"\nadapter = \"libtest_mimic_v1\"\nmarker = \"libtest_mimic\"\n\n[[analysis.test_harnesses]]\nregistration_id = \"h2\"\ntarget = \"tests/two.rs\"\nkind = \"custom_harness\"\nadapter = \"libtest_mimic_v1\"\nmarker = \"libtest_mimic\"\n\n[languages.python]\nhandwritten_files = [\"build/lib/pipeline.py\"]\n\n[languages.typescript]\nhandwritten_files = [\"dist/app.ts\"]\n",
    )?;
    write(&root, "tests/one.rs", "")?;
    let result = validate_config(&root);
    let _ = fs::remove_dir_all(&root);
    let error = result
        .err()
        .ok_or("missing preview-language files must fail")?;
    for expected in [
        "ripr.toml names 3 paths",
        "- analysis.test_harnesses[1].target: `tests/two.rs`",
        "- languages.python.handwritten_files: `build/lib/pipeline.py`",
        "- languages.typescript.handwritten_files: `dist/app.ts`",
    ] {
        if !error.contains(expected) {
            return Err(format!("missing `{expected}` in: {error}"));
        }
    }
    if error.contains("`tests/one.rs`") {
        return Err(format!("a present harness target was named: {error}"));
    }
    Ok(())
}

/// Review of #15535: analysis does not follow links below the root, so a
/// declared path reached through a link would be skipped. A linked leaf and
/// a linked parent both count as missing; the regular files beside them pass.
#[cfg(unix)]
#[test]
fn linked_leaf_and_linked_parent_count_as_missing() -> Result<(), String> {
    let root = workspace("linked")?;
    write(&root, CONFIG_FILE_NAME, ALL_KEYS)?;
    write(&root, "tests/harness.rs", "")?;
    write(&root, "shared/support.rs", "")?;
    write(&root, "real_gen/handwritten.rs", "")?;
    let linked = (|| {
        std::os::unix::fs::symlink(
            root.join("shared/support.rs"),
            root.join("tests/support.rs"),
        )?;
        fs::create_dir_all(root.join("src"))?;
        std::os::unix::fs::symlink(root.join("real_gen"), root.join("src/gen"))
    })();
    if let Err(error) = linked {
        let _ = fs::remove_dir_all(&root);
        return Err(error.to_string());
    }
    let result = validate_config(&root);
    let _ = fs::remove_dir_all(&root);
    let error = result.err().ok_or("linked declared paths must fail")?;
    for expected in [
        "ripr.toml names 2 paths",
        "- analysis.production_like_targets: `tests/support.rs`",
        "- languages.rust.handwritten_files: `src/gen/handwritten.rs`",
        "Links are not followed.",
    ] {
        if !error.contains(expected) {
            return Err(format!("missing `{expected}` in: {error}"));
        }
    }
    if error.contains("`tests/harness.rs`") {
        return Err(format!("the regular harness file must pass: {error}"));
    }
    Ok(())
}

/// Whether the temp filesystem resolves a differently cased name.
fn host_is_case_insensitive() -> Result<bool, String> {
    let root = workspace("case-probe")?;
    let result = write(&root, "x", "").map(|()| root.join("X").exists());
    let _ = fs::remove_dir_all(&root);
    result
}

/// #16396: a wrong-case entry is refused on every host. A case-sensitive host
/// keeps it missing and names the real spelling; a case-insensitive host
/// resolves it and asks for the on-disk spelling.
#[test]
fn wrong_case_entries_are_refused_with_the_real_spelling() -> Result<(), String> {
    let insensitive = host_is_case_insensitive()?;
    let root = workspace("wrong-case")?;
    let config =
        "[analysis]\nproduction_like_targets = [\"tests/Support.rs\", \"Tests/support.rs\"]\n";
    write(&root, CONFIG_FILE_NAME, config)?;
    write(&root, "tests/support.rs", "")?;
    let result = validate_config(&root);
    let _ = fs::remove_dir_all(&root);
    let error = result.err().ok_or("wrong-case entries must fail")?;
    let expected: &[&str] = if insensitive {
        &[
            "- analysis.production_like_targets: `tests/Support.rs` is spelled `tests/support.rs` on disk",
            "- analysis.production_like_targets: `Tests/support.rs` is spelled `tests/support.rs` on disk",
            "Copy the on-disk spelling into ripr.toml.",
        ]
    } else {
        &[
            "`tests/Support.rs` (a differently cased entry exists: `tests/support.rs`; copy that spelling)",
            "`Tests/support.rs` (a differently cased entry exists: `tests/support.rs`; copy that spelling)",
        ]
    };
    for want in expected {
        if !error.contains(want) {
            return Err(format!("missing `{want}` in: {error}"));
        }
    }
    Ok(())
}

/// #16396: a differently cased directory would be refused too, so the refusal
/// must not tell the user to copy its spelling.
#[test]
fn a_differently_cased_directory_is_not_offered_as_the_spelling() -> Result<(), String> {
    let root = workspace("wrong-case-dir")?;
    write(
        &root,
        CONFIG_FILE_NAME,
        "[analysis]\nproduction_like_targets = [\"tests/Support.rs\"]\n",
    )?;
    fs::create_dir_all(root.join("tests/support.rs")).map_err(|error| error.to_string())?;
    let result = validate_config(&root);
    let _ = fs::remove_dir_all(&root);
    let error = result.err().ok_or("a directory spelling must fail")?;
    if !error.contains("`tests/Support.rs`") {
        return Err(format!("entry not named in: {error}"));
    }
    if error.contains("copy that spelling") || error.contains("on-disk spelling") {
        return Err(format!("a directory must not be offered: {error}"));
    }
    Ok(())
}
