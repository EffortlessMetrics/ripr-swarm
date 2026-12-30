//! What `ripr.toml` kept out of a diff-scoped review (#21216).
//!
//! `analysis_scope` carries two optional lists, so the gate can name them
//! instead of reading a change that configuration hid as a clean result. This
//! module owns both keys: the review writes them, and the Markdown report and
//! the gate read them back. Neither list blocks: excluded files are scope the
//! repository asked for (#13894).

use serde_json::{Value, json};

/// Changed Rust files that `[languages.rust] generated_file_patterns` left out.
pub(crate) const CONFIG_EXCLUDED_FILES: &str = "config_excluded_files";
/// Changed files `.gitattributes` marks `linguist-generated` or `linguist-vendored`.
pub(crate) const GITATTRIBUTES_EXCLUDED_FILES: &str = "gitattributes_excluded_files";
/// `ripr.toml` files that apply to the root and that the reviewed range changes.
pub(crate) const CONFIG_CHANGED_FILES: &str = "config_changed_files";

/// A change that regenerates a tree can leave out hundreds of files. The JSON
/// lists all of them; a sentence names this many and counts the rest.
const NAMED_FILES: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReviewConfigScope {
    pub(crate) excluded_files: Vec<String>,
    pub(crate) gitattributes_excluded_files: Vec<String>,
    pub(crate) changed_config_files: Vec<String>,
}

impl ReviewConfigScope {
    /// Writes each list only when it holds something, so a review that
    /// configuration did not touch keeps its bytes.
    pub(super) fn insert_into(&self, scope: &mut Value) {
        for (key, files) in [
            (CONFIG_EXCLUDED_FILES, &self.excluded_files),
            (
                GITATTRIBUTES_EXCLUDED_FILES,
                &self.gitattributes_excluded_files,
            ),
            (CONFIG_CHANGED_FILES, &self.changed_config_files),
        ] {
            if !files.is_empty() {
                scope[key] = json!(files);
            }
        }
    }
}

/// One warning per disclosed list. A list with the wrong shape warns too: it
/// cannot show that configuration hid nothing.
pub(crate) fn config_scope_warnings(scope: &Value) -> Vec<String> {
    let mut warnings = Vec::new();
    match named_files(scope, CONFIG_EXCLUDED_FILES) {
        Listed::Nothing => {}
        Listed::Files(files) => warnings.push(format!(
            "analysis_scope lists {CONFIG_EXCLUDED_FILES} (changed, but left out by \
             `[languages.rust] generated_file_patterns` in ripr.toml): {files}; nothing was \
             judged for them, so the absence of a gate candidate there is not evidence that \
             their changes are tested; narrow the pattern to have them judged, then rerun"
        )),
        Listed::Malformed => warnings.push(malformed(CONFIG_EXCLUDED_FILES)),
    }
    match named_files(scope, GITATTRIBUTES_EXCLUDED_FILES) {
        Listed::Nothing => {}
        Listed::Files(files) => warnings.push(format!(
            "analysis_scope lists {GITATTRIBUTES_EXCLUDED_FILES} (changed, but left out because \
             `.gitattributes` marks them `linguist-generated` or `linguist-vendored`): {files}; \
             nothing was judged for them, so the absence of a gate candidate there is not \
             evidence that their changes are tested; unset the attribute to have them judged, \
             then rerun"
        )),
        Listed::Malformed => warnings.push(malformed(GITATTRIBUTES_EXCLUDED_FILES)),
    }
    match named_files(scope, CONFIG_CHANGED_FILES) {
        Listed::Nothing => {}
        Listed::Files(files) => warnings.push(format!(
            "analysis_scope lists {CONFIG_CHANGED_FILES}: the evaluated range changes {files}, \
             so this change was judged with settings it brings itself; review those settings, \
             because they can exclude files or switch classes of findings off"
        )),
        Listed::Malformed => warnings.push(malformed(CONFIG_CHANGED_FILES)),
    }
    warnings
}

/// The scope lines of the review-comments Markdown.
pub(super) fn config_scope_markdown(scope: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    if let Listed::Files(files) = named_files(scope, CONFIG_EXCLUDED_FILES) {
        lines.push(format!(
            "- left out by `generated_file_patterns` in `ripr.toml`, not judged: {files}"
        ));
    }
    if let Listed::Files(files) = named_files(scope, GITATTRIBUTES_EXCLUDED_FILES) {
        lines.push(format!(
            "- left out by `.gitattributes` (`linguist-generated` / `linguist-vendored`), not \
             judged: {files}"
        ));
    }
    if let Listed::Files(files) = named_files(scope, CONFIG_CHANGED_FILES) {
        lines.push(format!("- settings changed in this range: {files}"));
    }
    lines
}

fn malformed(key: &str) -> String {
    format!(
        "analysis_scope has a malformed {key}, so what configuration kept out of this run is \
         not established; regenerate the gate input, then rerun"
    )
}

enum Listed {
    Nothing,
    Files(String),
    Malformed,
}

fn named_files(scope: &Value, key: &str) -> Listed {
    let items = match scope.get(key) {
        None => return Listed::Nothing,
        Some(Value::Array(items)) if items.is_empty() => return Listed::Nothing,
        Some(Value::Array(items)) => items,
        Some(_) => return Listed::Malformed,
    };
    let Some(files) = items.iter().map(Value::as_str).collect::<Option<Vec<_>>>() else {
        return Listed::Malformed;
    };
    let mut named = files
        .iter()
        .take(NAMED_FILES)
        .map(|file| crate::output::markdown::code_span(file))
        .collect::<Vec<_>>()
        .join(", ");
    if files.len() > NAMED_FILES {
        named.push_str(&format!(" and {} more", files.len() - NAMED_FILES));
    }
    Listed::Files(named)
}

#[cfg(test)]
mod tests;
