#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "config"))]
use super::*;

fn scratch(name: &str, files: &[&str]) -> Result<std::path::PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-13618-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos())
    ));
    for file in files {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?)
            .map_err(|err| format!("create dir: {err}"))?;
        std::fs::write(&path, "x = 1\n").map_err(|err| format!("write: {err}"))?;
    }
    Ok(root)
}

#[cfg(unix)]
#[test]
fn shallow_extensions_follow_one_directory_link_and_match_entry_names() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let external = tempfile::tempdir()?;
    std::fs::create_dir(external.path().join("deep"))?;
    std::fs::write(external.path().join("deep/ignored.ts"), "")?;
    std::fs::write(external.path().join("visible.mjs"), "")?;
    std::os::unix::fs::symlink(external.path(), root.path().join("linked"))?;
    std::os::unix::fs::symlink("missing", root.path().join("dangling.py"))?;
    assert_eq!(
        detect_languages(root.path()),
        [LanguageId::JavaScript, LanguageId::Python]
    );

    std::fs::create_dir(root.path().join("named.ts"))?;
    assert_eq!(
        detect_languages(root.path()),
        [LanguageId::TypeScript, LanguageId::Python]
    );
    Ok(())
}

#[test]
fn nested_package_detects_python_only_when_no_other_language_claims_the_root() -> Result<(), String>
{
    let mono = scratch("mono", &["services/a/pyproject.toml"])?;
    assert_eq!(detect_languages(&mono), vec![LanguageId::Python]);
    // Negative controls: a PyO3-style Rust root and a TypeScript root with a
    // nested Python package are not Python monorepos.
    let rust = scratch("rust", &["Cargo.toml", "bindings/python/pyproject.toml"])?;
    assert!(!detect_languages(&rust).contains(&LanguageId::Python));
    assert!(nested_python_packages_unclaimed(&rust).is_empty());
    let ts = scratch("ts", &["tsconfig.json", "tools/py/pyproject.toml"])?;
    assert!(!detect_languages(&ts).contains(&LanguageId::Python));
    let js = scratch("js", &["jsconfig.json", "tools/py/pyproject.toml"])?;
    assert!(!detect_languages(&js).contains(&LanguageId::Python));
    for root in [mono, rust, ts, js] {
        std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;
    }
    Ok(())
}
