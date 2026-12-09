#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::disk_spelling"))]
use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

/// A fresh directory with `files` written under it. A serial, not a clock,
/// names it: Darwin's clock is too coarse to separate parallel tests.
fn tree(label: &str, files: &[&str]) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-disk-spelling-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    for file in files {
        let path = root.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, "x").map_err(|error| error.to_string())?;
    }
    Ok(root)
}

#[cfg(feature = "lang-python")]
/// These rows hold on a case-insensitive host too, where the host itself
/// would open `tests/helper.py` for `tests/Helper.py`: the answer comes from
/// the listing, so every platform reads the same.
#[test]
fn a_name_listed_only_in_another_letter_case_is_not_present() -> Result<(), String> {
    let root = tree("leaf", &["tests/Helper.py", "pkg/__init__.py"])?;
    assert!(leaf_listed_exactly(&root.join("tests/Helper.py")));
    assert!(!leaf_listed_exactly(&root.join("tests/helper.py")));
    assert!(exists_exactly(&root.join("tests/Helper.py")));
    assert!(!exists_exactly(&root.join("tests/helper.py")));
    assert!(is_file_exactly(&root.join("tests/Helper.py")));
    assert!(!is_file_exactly(&root.join("tests/HELPER.py")));
    assert!(!is_file_exactly(&root.join("tests")));
    assert!(is_dir_exactly(&root.join("pkg")));
    assert!(!is_dir_exactly(&root.join("Pkg")));
    assert!(!is_dir_exactly(&root.join("pkg/__init__.py")));
    symlink_metadata_exactly(&root.join("tests/Helper.py")).map_err(|error| error.to_string())?;
    let folded = symlink_metadata_exactly(&root.join("tests/helper.py"));
    assert_eq!(
        folded.map_err(|error| error.kind()).err(),
        Some(std::io::ErrorKind::NotFound)
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(feature = "lang-python")]
/// A parent that cannot be listed keeps the host's answer instead of
/// inventing an absence: the callers treat presence as the conservative
/// side.
#[test]
fn an_unlistable_parent_keeps_the_hosts_answer() {
    let missing = std::env::temp_dir().join("ripr-disk-spelling-no-such-dir/x/helper.py");
    assert!(leaf_listed_exactly(&missing));
    assert!(!exists_exactly(&missing));
    assert!(leaf_listed_exactly(Path::new("/")));
}

#[cfg(feature = "lang-typescript")]
#[test]
fn spelling_tells_a_case_variant_from_an_absent_path() -> Result<(), String> {
    let root = tree("walk", &["generated/Owner.ts"])?;
    let spelled = |relative: &str| {
        spelling_with(&root, Path::new(relative), |dir| {
            DirNames::read(dir).map(Arc::new)
        })
    };
    assert_eq!(spelled("generated/Owner.ts"), DiskSpelling::Exact);
    assert_eq!(spelled("./generated/./Owner.ts"), DiskSpelling::Exact);
    assert_eq!(spelled("generated/owner.ts"), DiskSpelling::CaseVariant);
    assert_eq!(spelled("Generated/Owner.ts"), DiskSpelling::CaseVariant);
    assert_eq!(spelled("generated/other.ts"), DiskSpelling::Absent);
    assert_eq!(spelled("../generated/Owner.ts"), DiskSpelling::Unknown);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn dir_names_refuse_a_name_listed_in_two_letter_cases() {
    let mut names = DirNames::default();
    for name in ["Owner.ts", "owner.ts", "index.ts"] {
        *names.lowered.entry(name.to_lowercase()).or_default() += 1;
        names.exact.insert(name.to_string());
    }
    assert_eq!(names.spells("index.ts"), Some(true));
    assert_eq!(names.spells("Owner.ts"), None);
    assert_eq!(names.spells("Index.ts"), None);
    assert_eq!(names.spells("absent.ts"), Some(false));
    assert!(names.lists_folded("INDEX.TS"));
    assert!(names.any_folded(|name| name == "owner.ts"));
}
