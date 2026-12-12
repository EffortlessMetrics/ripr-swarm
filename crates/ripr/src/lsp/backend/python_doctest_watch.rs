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
mod tests;
