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
