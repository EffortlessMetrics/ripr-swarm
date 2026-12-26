use super::{Backend, Path, PythonDoctestInputs};

#[test]
fn configured_doctest_watchers_cover_real_inputs_in_both_client_forms() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-doctest-watch-{}",
        crate::testing::unique_temp_suffix()
    ));
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    let config = root.join("pytest.ini");
    std::fs::write(
        &config,
        "[pytest]\naddopts = --doctest-glob=docs/usage*.rst\ntestpaths = docs\n",
    )
    .map_err(|err| err.to_string())?;
    let inputs = PythonDoctestInputs::read(&root);
    // pytest's * also crosses directory separators; the LSP transport
    // watches the suffix and the event reader applies the exact glob.
    for relative in ["docs/usage.rst", "docs/usage/sub/guide.rst"] {
        assert!(inputs.is_text_input(Path::new(relative)), "{relative}");
    }
    for relative in [
        "docs/other.rst",
        "elsewhere/docs/usage.rst",
        "docs/.hidden/usage.rst",
        "docs/test.py",
    ] {
        assert!(!inputs.is_text_input(Path::new(relative)), "{relative}");
    }
    assert!(inputs.is_input(Path::new("docs/conftest.py")));
    assert!(inputs.is_input(Path::new("pyproject.toml")));
    let patterns = inputs.watch_patterns();
    let base = crate::output::path::path_display_lossy(&root);
    for relative in [true, false] {
        let watchers = Backend::root_input_watchers(&root, relative, &patterns)?;
        for pattern in ["**/*.rst", "**/conftest.py", "pytest.ini"] {
            let expected = if relative {
                serde_json::json!({"baseUri": super::super::file_uri_for_path(&root)?.as_str(), "pattern": pattern})
            } else {
                serde_json::json!(format!("{base}/{pattern}"))
            };
            assert!(
                watchers
                    .iter()
                    .any(|watcher| watcher["globPattern"] == expected),
                "{expected}"
            );
        }
    }

    std::fs::write(&config, "[pytest]\naddopts = --doctest-glob=*.txt\n")
        .map_err(|err| err.to_string())?;
    let updated = PythonDoctestInputs::read(&root);
    assert!(updated.watch_patterns().contains(&"**/*.txt".to_owned()));
    assert!(!updated.is_text_input(Path::new("docs/usage.rst")));
    std::fs::remove_file(&config).map_err(|err| err.to_string())?;
    let disabled = PythonDoctestInputs::read(&root);
    assert!(!disabled.is_input(Path::new("docs/conftest.py")));
    assert!(!disabled.is_text_input(Path::new("docs/usage.txt")));
    assert!(disabled.is_input(Path::new("pytest.ini")));
    std::fs::remove_dir(&root).map_err(|err| err.to_string())?;
    Ok(())
}
