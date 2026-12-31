//! Why project detection left a preview adapter off (#17738).
//!
//! With no `[languages] enabled` list, ripr turns Python and TypeScript on
//! when it finds a project file or source where it looks for them. The
//! not-enabled note names those places, read from the lists detection itself
//! uses, so a reader whose code lives elsewhere sees why it was skipped.

use std::path::Path;

use crate::config::{
    JAVASCRIPT_LED_MANIFESTS, JAVASCRIPT_LED_SOURCE_DIRS, NESTED_PYTHON_PACKAGE_MARKERS,
    PYTHON_PROJECT_MARKERS, PYTHON_SOURCE_DIR_MARKERS, RiprConfig, TYPESCRIPT_PROJECT_MARKERS,
    TYPESCRIPT_SOURCE_DIR_MARKERS, languages_enabled_is_explicit,
};

/// The sentence for one not-enabled adapter, or `None` when an explicit
/// `languages.enabled` list decided: the edit printed below the note already
/// names that list. `language` is the advisory's wire name.
pub(super) fn not_enabled_reason(
    language: &str,
    root: &Path,
    config: &RiprConfig,
) -> Option<String> {
    if languages_enabled_is_explicit(config) {
        return None;
    }
    match language {
        "python" => Some(format!(
            "ripr turns Python on by itself when the root has {}, Python source at the root or under {}, or a Python package ({}, or `requirements.txt` beside `manage.py` or a {} with Python source) up to three folders down, outside test, example and docs folders. It found none of these.",
            one_of(PYTHON_PROJECT_MARKERS, ""),
            one_of(PYTHON_SOURCE_DIR_MARKERS, "/"),
            one_of(NESTED_PYTHON_PACKAGE_MARKERS, ""),
            one_of(PYTHON_SOURCE_DIR_MARKERS, "/"),
        )),
        "typescript" | "javascript" => {
            // Beside a Rust crate, detection reads package source only at the
            // root and under `src/` (#11418).
            let beside_crate = root.join("Cargo.toml").is_file();
            let package_dirs: Vec<&str> = JAVASCRIPT_LED_SOURCE_DIRS
                .iter()
                .copied()
                .filter(|dir| !beside_crate || *dir == "src")
                .collect();
            Some(format!(
                "ripr turns TypeScript and JavaScript on by itself when the root has {}, TypeScript source under {}, or a {} with JavaScript or TypeScript source beside it or under {}. It found none of these.",
                one_of(TYPESCRIPT_PROJECT_MARKERS, ""),
                one_of(TYPESCRIPT_SOURCE_DIR_MARKERS, "/"),
                one_of(JAVASCRIPT_LED_MANIFESTS, ""),
                one_of(&package_dirs, "/"),
            ))
        }
        _ => None,
    }
}

/// `` `a`, `b` or `c` ``, each name followed by `suffix`.
fn one_of(names: &[&str], suffix: &str) -> String {
    let quoted: Vec<String> = names
        .iter()
        .map(|name| format!("`{name}{suffix}`"))
        .collect();
    match quoted.as_slice() {
        [head @ .., last] if !head.is_empty() => format!("{} or {last}", head.join(", ")),
        _ => quoted.concat(),
    }
}
