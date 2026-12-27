//! #16396: component spelling against an injected directory listing.

use super::{disk_spelling, real_spelling};
use std::fs;

fn listing(prefix: &[String]) -> Option<Vec<String>> {
    let names: &[&str] = match prefix.join("/").as_str() {
        "" => &["tests", "src", "ripr.toml"],
        "tests" => &["support.rs", "Other.rs"],
        "src" => &["lib.rs", "LIB.rs", "lib2.rs"],
        _ => return None,
    };
    Some(names.iter().map(|name| (*name).to_string()).collect())
}

fn parts(path: &str) -> Vec<String> {
    path.split('/').map(str::to_string).collect()
}

fn spelled(path: &str) -> Option<String> {
    real_spelling(&parts(path), &mut listing)
}

#[test]
fn exact_spelling_reports_nothing() {
    assert_eq!(spelled("tests/support.rs"), None);
}

#[test]
fn wrong_case_leaf_reports_the_real_spelling() {
    assert_eq!(
        spelled("tests/Support.rs"),
        Some("tests/support.rs".to_string())
    );
}

#[test]
fn wrong_case_ancestor_reports_the_real_spelling() {
    assert_eq!(
        spelled("Tests/support.rs"),
        Some("tests/support.rs".to_string())
    );
}

#[test]
fn wrong_case_leaf_and_ancestor_are_both_repaired() {
    assert_eq!(
        spelled("TESTS/SUPPORT.RS"),
        Some("tests/support.rs".to_string())
    );
}

#[test]
fn a_missing_component_is_not_a_case_match() {
    assert_eq!(spelled("tests/absent.rs"), None);
    assert_eq!(spelled("docs/support.rs"), None);
}

#[test]
fn an_exact_entry_wins_over_a_case_variant_sibling() {
    assert_eq!(spelled("src/lib.rs"), None);
    assert_eq!(spelled("src/LIB.rs"), None);
}

#[test]
fn an_ambiguous_case_fold_is_not_guessed() {
    assert_eq!(spelled("src/Lib.rs"), None);
}

#[test]
fn an_unlistable_directory_reports_nothing() {
    assert_eq!(spelled("src/lib2.rs/x"), None);
}

#[test]
fn disk_spelling_reads_real_directory_entries() -> Result<(), String> {
    let suffix = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-config-spelling-{suffix}"));
    fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    fs::write(root.join("tests/support.rs"), "").map_err(|error| error.to_string())?;
    let exact = disk_spelling(&root, "tests/support.rs");
    let leaf = disk_spelling(&root, "tests/Support.rs");
    let ancestor = disk_spelling(&root, "./Tests/support.rs");
    let _ = fs::remove_dir_all(&root);
    assert_eq!(exact, None);
    assert_eq!(leaf.as_deref(), Some("tests/support.rs"));
    assert_eq!(ancestor.as_deref(), Some("tests/support.rs"));
    Ok(())
}

/// An entry that is not valid UTF-8 must not blind the whole listing.
/// APFS refuses such a name (EILSEQ), so there is no entry to list there.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn a_non_utf8_sibling_does_not_hide_the_real_spelling() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let suffix = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-config-spelling-utf8-{suffix}"));
    fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    fs::write(root.join("tests/support.rs"), "").map_err(|error| error.to_string())?;
    let odd = root.join("tests").join(OsStr::from_bytes(b"odd\xff.rs"));
    let created = fs::write(odd, "");
    let leaf = disk_spelling(&root, "tests/Support.rs");
    let _ = fs::remove_dir_all(&root);
    created.map_err(|error| error.to_string())?;
    assert_eq!(leaf.as_deref(), Some("tests/support.rs"));
    Ok(())
}

/// `\` is an ordinary name character on Unix, not a separator.
#[cfg(unix)]
#[test]
fn a_backslash_is_a_name_character_on_unix() -> Result<(), String> {
    let suffix = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-config-spelling-bs-{suffix}"));
    let made = fs::create_dir_all(root.join("tests"))
        .and_then(|()| fs::write(root.join("tests/support.rs"), ""));
    let result = disk_spelling(&root, "tests\\Support.rs");
    let _ = fs::remove_dir_all(&root);
    made.map_err(|error| error.to_string())?;
    assert_eq!(result, None);
    Ok(())
}
