//! Where a plain `mod name;` can find its file (#22076).
//!
//! rustc looks for an out-of-line module only below the declaring file's own
//! module directory: the file's directory for a crate root or a `mod.rs`, and
//! `<dir>/<stem>/` for any other module file. An inline module adds directories
//! below that. So `mod tests;` in one package says nothing about a `tests.rs`
//! in another, or below a sibling module of the same package.

use super::{MountToken, mount_tokens};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Names the workspace spells that may make a module file its own directory's
/// owner: a `#[path]` or `include!` operand, or a manifest target.
#[derive(Default)]
pub(super) struct SpelledFiles {
    /// Lowercased stems written before `.rs` in any source.
    sources: BTreeSet<String>,
    /// Lowercased words of every `Cargo.toml`, with `-` read as `_`. A target
    /// may name its file or leave it to the target's name.
    manifests: BTreeSet<String>,
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

impl SpelledFiles {
    /// `lowered` is the source text in ASCII lowercase.
    pub(super) fn read_source(&mut self, lowered: &str) {
        for (at, _) in lowered.match_indices(".rs") {
            let before = &lowered[..at];
            let start = before
                .char_indices()
                .rev()
                .take_while(|&(_, ch)| is_word(ch))
                .last()
                .map_or(at, |(start, _)| start);
            self.sources.insert(before[start..].to_string());
        }
    }

    pub(super) fn read_manifest(&mut self, text: &str) {
        let lowered = text.to_ascii_lowercase().replace('-', "_");
        self.manifests.extend(
            lowered
                .split(|ch| !is_word(ch))
                .filter(|word| !word.is_empty())
                .map(str::to_string),
        );
    }

    fn may_own_its_directory(&self, stem: &str) -> bool {
        let stem = stem.to_ascii_lowercase();
        !stem.chars().all(is_word) || self.sources.contains(&stem) || self.manifests.contains(&stem)
    }
}

/// Whether the source holds a `path = ".."` attribute. On an inline module it
/// moves the directory the modules inside are looked up in.
pub(super) fn remaps_module_paths(source: &str) -> bool {
    mount_tokens(source).windows(3).any(|window| {
        matches!(
            window,
            [MountToken::Ident(word), MountToken::Punct('='), MountToken::Str(_)] if word == "path"
        )
    })
}

/// The directory below which the plain out-of-line modules of `source` lie.
/// A file that may be a crate root or be mounted by path owns its whole
/// directory, so the answer is never narrower than what rustc searches.
fn module_dir(source: &Path, spelled: &SpelledFiles) -> Option<PathBuf> {
    let dir = source.parent()?;
    let name = source.file_name()?.to_str()?;
    let stem = source.file_stem()?.to_str()?;
    let in_target_dir = dir
        .file_name()
        .and_then(|dir| dir.to_str())
        .is_some_and(|dir| matches!(dir, "bin" | "examples" | "tests" | "benches"));
    let owns_dir = matches!(name, "mod.rs" | "lib.rs" | "main.rs" | "build.rs")
        || in_target_dir
        || spelled.may_own_its_directory(stem);
    Some(if owns_dir {
        dir.to_path_buf()
    } else {
        dir.join(stem)
    })
}

/// Whether a plain `mod` in `source` can name `file`. Both are
/// workspace-relative; a source outside the workspace root (`None`) is doubt.
pub(super) fn plain_module_may_reach(
    source: Option<&Path>,
    file: &Path,
    spelled: &SpelledFiles,
) -> bool {
    source
        .and_then(|source| module_dir(source, spelled))
        .is_none_or(|dir| file.starts_with(dir))
}
