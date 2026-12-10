//! Saved inputs used by the editor to follow pytest doctest collection.
use super::{PytestSection, matches_collection, pytest_section, readable_globs, skipped_directory};
use std::collections::BTreeSet;
use std::path::Path;

/// The pytest inputs whose on-disk changes can alter doctest evidence for a
/// different, already open Python owner. Globs and testpaths are interpreted
/// by the same reader used to collect examples, including for deleted files.
pub(crate) struct PythonDoctestInputs {
    section: Option<PytestSection>,
    globs: Vec<String>,
}

impl PythonDoctestInputs {
    const CONFIG_FILES: [&str; 7] = [
        ".pytest.ini",
        "pytest.toml",
        ".pytest.toml",
        "pytest.ini",
        "pyproject.toml",
        "tox.ini",
        "setup.cfg",
    ];

    pub(crate) fn read(root: &Path) -> Self {
        let section = pytest_section(root);
        let globs = section.as_ref().map(readable_globs).unwrap_or_default();
        Self { section, globs }
    }

    fn collects_doctests(&self) -> bool {
        !self.globs.is_empty()
            || self.section.as_ref().is_some_and(|section| {
                !section.refuses("")
                    && section
                        .addopts
                        .iter()
                        .any(|option| option == "--doctest-modules")
            })
    }

    pub(crate) fn is_text_input(&self, relative: &Path) -> bool {
        let Some(section) = &self.section else {
            return false;
        };
        text_input_path(relative) && matches_collection(section, &self.globs, relative)
    }

    pub(crate) fn is_input(&self, relative: &Path) -> bool {
        Self::CONFIG_FILES
            .iter()
            .any(|name| relative == Path::new(name))
            || (relative
                .file_name()
                .is_some_and(|name| name == "conftest.py")
                && self.collects_doctests()
                && !under_skipped_directory(relative))
            || self.is_text_input(relative)
    }

    pub(crate) fn watch_patterns(&self) -> Vec<String> {
        let mut patterns: BTreeSet<String> =
            Self::CONFIG_FILES.into_iter().map(String::from).collect();
        if self.collects_doctests() {
            patterns.insert("**/conftest.py".to_string());
        }
        for glob in &self.globs {
            // pytest's '*' can span '/'; LSP's single '*' cannot. Watch a
            // transport superset using the terminal literal suffix, then
            // apply the exact configured glob and testpaths to delivered events.
            let base = glob.rsplit('/').next().unwrap_or(glob);
            let suffix = base
                .rsplit(|ch: char| !ch.is_alphanumeric() && !matches!(ch, '.' | '_' | '-'))
                .next()
                .unwrap_or("");
            let wildcard = if suffix.len() < base.len() { "*" } else { "" };
            patterns.insert(format!("**/{wildcard}{suffix}"));
        }
        patterns.into_iter().collect()
    }
}

fn under_skipped_directory(relative: &Path) -> bool {
    relative.parent().is_some_and(|parent| {
        parent
            .iter()
            .any(|part| part.to_str().is_none_or(skipped_directory))
    })
}

fn text_input_path(relative: &Path) -> bool {
    relative
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| !name.ends_with(".py"))
        && !under_skipped_directory(relative)
}
