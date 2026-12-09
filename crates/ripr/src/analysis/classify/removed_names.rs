//! The names on the lines a diff removes, in any changed file (#17328).
//!
//! An owner every line of which the diff adds, with no removed line inside
//! it, may still be an old function the diff moved: within its file (the
//! removed block sits elsewhere) or from another file. A moved owner has an
//! old version, so a pin that needs the owner to be new must ask whether any
//! removed line could be that old version.

use std::collections::BTreeSet;

use crate::analysis::diff::ChangedFile;

/// The identifier tokens of every line the diff removes, across all of its
/// changed files, and whether those files hold every removed line.
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct RemovedLineNames {
    tokens: BTreeSet<String>,
    /// The diff deleted no file and left out, truncated or misread no
    /// section, so no removed line is missing from `tokens`.
    complete: bool,
}

impl RemovedLineNames {
    /// `complete`: the caller knows `files` holds every line the diff
    /// removes. A deleted file is never a changed file, so its lines are
    /// not read here.
    pub(in crate::analysis) fn from_changed_files<'a>(
        files: impl IntoIterator<Item = &'a ChangedFile>,
        complete: bool,
    ) -> Self {
        let mut tokens = BTreeSet::new();
        for file in files {
            for line in &file.removed_lines {
                tokens.extend(identifier_tokens(&line.text).map(str::to_owned));
            }
        }
        Self { tokens, complete }
    }

    /// Whether some removed line may be the old version of the function
    /// named `owner` (its last `::` segment): a removed line names it, or
    /// a removed line declares any function, which a rename may have moved
    /// to `owner`. Comments and strings are not skipped, so a mention there
    /// answers yes too, as does a reading that may miss removed lines.
    pub(in crate::analysis) fn may_hold_old_owner(&self, owner: &str) -> bool {
        let name = owner.rsplit("::").next().unwrap_or(owner);
        let name = name.strip_prefix("r#").unwrap_or(name);
        !self.complete || self.tokens.contains("fn") || self.tokens.contains(name)
    }
}

/// Identifier-shaped tokens of `text`: runs of ASCII letters, digits and
/// `_`. A raw identifier `r#name` yields `name` (and `r`).
fn identifier_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c == '_' || c.is_ascii_alphanumeric()))
        .filter(|token| !token.is_empty())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::RemovedLineNames;
    use crate::analysis::diff::{ChangedFile, ChangedLine};

    fn removed(path: &str, lines: &[&str]) -> ChangedFile {
        ChangedFile {
            path: PathBuf::from(path),
            added_lines: Vec::new(),
            removed_lines: lines
                .iter()
                .enumerate()
                .map(|(at, text)| ChangedLine {
                    line: at + 1,
                    new_side_line: at + 1,
                    text: (*text).to_owned(),
                })
                .collect(),
        }
    }

    /// #17328: a removed declaration of the owner anywhere in the diff, a
    /// removed line naming it, any removed function declaration, or a
    /// reading that may miss removed lines may hold the moved owner's old
    /// version; unrelated removals in a complete reading do not.
    #[test]
    fn a_removed_line_naming_the_owner_or_declaring_a_function_may_hold_it() {
        for lines in [
            ["    pub fn is_stable(&self) -> bool {"],
            ["pub(crate) const async fn is_stable<T>(&self) -> bool {"],
            ["    assert!(v.is_stable());"],
            ["    fn r#is_stable(&self) -> bool {"],
            ["    fn was_stable(&self) -> bool {"],
        ] {
            let names = RemovedLineNames::from_changed_files(
                [
                    &removed("src/other.rs", &["// unrelated"]),
                    &removed("src/old.rs", &lines),
                ],
                true,
            );
            assert!(names.may_hold_old_owner("Version::is_stable"), "{lines:?}");
            assert!(names.may_hold_old_owner("is_stable"), "{lines:?}");
        }
        let unrelated = removed(
            "src/lib.rs",
            &["    let stable = self.pre.len();", "// is_stable_now"],
        );
        let names = RemovedLineNames::from_changed_files([&unrelated], true);
        assert!(!names.may_hold_old_owner("is_stable"));
        assert!(!RemovedLineNames::from_changed_files([], true).may_hold_old_owner("is_stable"));
        // A reading that may miss removed lines (a deleted file) answers yes.
        let names = RemovedLineNames::from_changed_files([&unrelated], false);
        assert!(names.may_hold_old_owner("is_stable"));
        assert!(RemovedLineNames::default().may_hold_old_owner("is_stable"));
    }
}
