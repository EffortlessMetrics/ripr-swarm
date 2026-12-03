//! Commit-record parsing shared by `build.rs` and the crate's unit tests.
//!
//! `build.rs` includes this file with `#[path]`, and the crate compiles it
//! only under `cfg(test)`, so it must stay free of `crate::` paths and
//! dependencies.

/// Whether `value` is a full Git object id: 40 (SHA-1) or 64 (SHA-256)
/// lowercase hex digits. Abbreviated or decorated ids are not an identity.
pub(crate) fn is_full_commit_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The commit id and dirty flag that `cargo package` records in the
/// `.cargo_vcs_info.json` of every packaged crate:
///
/// ```json
/// {"git": {"sha1": "<40 hex>", "dirty": true}, "path_in_vcs": "crates/ripr"}
/// ```
///
/// `dirty` is present only when the package was made with `--allow-dirty`
/// from a modified tree. A record without a full commit id yields `None`.
pub(crate) fn parse_cargo_vcs_info(text: &str) -> Option<(String, bool)> {
    let sha1 = json_value_after_key(text, "sha1")?
        .strip_prefix('"')?
        .split('"')
        .next()?;
    if !is_full_commit_id(sha1) {
        return None;
    }
    let dirty = json_value_after_key(text, "dirty").is_some_and(|value| value.starts_with("true"));
    Some((sha1.to_string(), dirty))
}

/// The file a publish-stage package carries beside its manifest, holding the
/// commit the stage was checked out at (`xtask/src/publish_stage.rs`, #14198).
pub(crate) const PUBLISH_STAGE_MARKER: &str = ".ripr-publish-stage";

/// The identity of a package whose `.cargo_vcs_info.json` gave `commit` and
/// `dirty`, given the text of its [`PUBLISH_STAGE_MARKER`], if any.
///
/// A publish stage is a checkout of `commit` in which only inline
/// `#[cfg(test)]` modules were removed, so `cargo package` marks it dirty
/// although a build without `cfg(test)` compiles exactly the commit's code.
/// Such a package is identified by its commit as clean, but only when the
/// marker names that same commit; any other dirty package stays dirty.
pub(crate) fn publish_stage_identity(
    commit: String,
    dirty: bool,
    marker: Option<&str>,
) -> (String, bool) {
    let staged = dirty && marker.map(str::trim) == Some(commit.as_str());
    (commit, dirty && !staged)
}

/// The text after `"key"` and its `:` separator, with leading whitespace
/// removed.
fn json_value_after_key<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let quoted = format!("\"{key}\"");
    let (_, rest) = text.split_once(quoted.as_str())?;
    rest.trim_start().strip_prefix(':').map(str::trim_start)
}

#[cfg(test)]
#[path = "build_commit_record_tests.rs"]
mod tests;
