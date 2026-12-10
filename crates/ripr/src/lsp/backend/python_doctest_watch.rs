use super::{Backend, FileEvent, Path, Uri};

#[cfg(feature = "lang-python")]
use crate::analysis::language::{LanguageId, PythonDoctestInputs};

#[cfg(feature = "lang-python")]
impl Backend {
    fn python_doctest_inputs(&self, root: &Path) -> Option<PythonDoctestInputs> {
        self.analysis_config()?
            .repo_config()
            .languages()
            .enabled()
            .contains(&LanguageId::Python)
            .then(|| PythonDoctestInputs::read(root))
    }

    pub(super) fn python_doctest_patterns(&self, root: Option<&Path>) -> Vec<String> {
        root.and_then(|root| self.python_doctest_inputs(root))
            .map(|inputs| inputs.watch_patterns())
            .unwrap_or_default()
    }

    pub(super) fn python_doctest_event(&self, changes: &[FileEvent]) -> bool {
        let Some(root) = self.effective_root() else {
            return false;
        };
        let Some(inputs) = self.python_doctest_inputs(&root) else {
            return false;
        };
        changes.iter().any(|event| {
            relative_input(&root, &event.uri).is_some_and(|path| inputs.is_input(&path))
        })
    }

    pub(super) fn opened_python_doctest(&self, uri: &Uri) -> bool {
        let Some(root) = self.effective_root() else {
            return false;
        };
        let Some(path) = relative_input(&root, uri) else {
            return false;
        };
        if path.extension().is_some_and(|extension| extension == "py") {
            return false;
        }
        self.python_doctest_inputs(&root)
            .is_some_and(|inputs| inputs.is_text_input(&path))
    }
}

#[cfg(feature = "lang-python")]
fn relative_input(root: &Path, uri: &Uri) -> Option<std::path::PathBuf> {
    let path = super::path_from_file_uri(uri)?;
    super::root_relative_components(root, &path).map(|parts| parts.into_iter().collect())
}

#[cfg(not(feature = "lang-python"))]
impl Backend {
    pub(super) fn python_doctest_patterns(&self, _: Option<&Path>) -> Vec<String> {
        Vec::new()
    }
    pub(super) fn python_doctest_event(&self, _: &[FileEvent]) -> bool {
        false
    }
    pub(super) fn opened_python_doctest(&self, _: &Uri) -> bool {
        false
    }
}

#[cfg(all(test, feature = "lang-python"))]
mod tests {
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
}
