//! A source file's text is input whatever git would print for it (#14230).
//!
//! Git prints `Binary files a/x and b/x differ` (or a `GIT binary patch`
//! under `--binary`) instead of hunks when the path carries a `-diff` or
//! `binary` attribute, or a diff driver marked `binary`. Those can come from
//! `.git/info/attributes`, `core.attributesFile` or the system attributes
//! file, none of which is part of the repository, and git offers no way to
//! turn the per-repository file off. One checkout then analyzed a changed
//! source file and another reported it unread, with different input
//! identities for the same range.
//!
//! `--text` is the only flag that outranks the attribute, but it also turns
//! every image and archive into text, so the loader cannot pass it always.
//! Instead it reads the patch as before, and when a section for a source file
//! came back binary it asks git for those paths again with `--text` and takes
//! the text section in place of the binary one. A file that is not text is
//! left as git printed it: the text section is taken only when it holds no
//! NUL byte, so a UTF-16 source file or a real binary with a source
//! extension still reaches the binary-file disclosure of #15324.
//!
//! NUL is the test because it is git's own: without an attribute git calls
//! a blob binary when one of its first 8000 bytes is NUL, and prints
//! everything else as text, valid UTF-8 or not. A file git calls binary by
//! content takes the second read on every checkout, so the answer there
//! cannot differ. What remains is one case: a NUL past the first 8000 bytes,
//! on a line the patch shows, under a binary attribute. Git alone prints
//! that file as text and this loader leaves it binary and disclosed.

use std::ops::Range;

use super::super::path::{parse_git_old_path, parse_rename_from_path, parse_rename_to_path};
use crate::analysis::language::route;

#[cfg(test)]
mod tests;

/// Above this many paths the second read names no path, so the argument
/// list stays far below every platform's command-line limit.
const MAX_PATHSPECS: usize = 128;

/// A binary-rendered section of a patch for a file ripr analyzes.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct BinarySourceSection {
    /// The section's bytes in the patch, from its `diff --git` line.
    bytes: Range<usize>,
    /// The section's paths as git spells them relative to the diff root: the
    /// new path, preceded by the old one for a rename.
    paths: Vec<String>,
}

/// The binary-rendered sections of `patch` whose new path routes to an
/// analyzed language, in patch order. A deleted file is not one: it has no
/// new side to read.
pub(super) fn binary_source_sections(patch: &[u8]) -> Vec<BinarySourceSection> {
    sections(patch)
        .into_iter()
        .filter_map(|bytes| {
            let paths = binary_source_paths(&patch[bytes.clone()])?;
            Some(BinarySourceSection { bytes, paths })
        })
        .collect()
}

/// The pathspec arguments that limit the second read to `sections`, or
/// none when there are too many to name. `relative` is whether the diff runs
/// with `--relative`, where git spells paths from the working directory
/// rather than from the top of the repository.
pub(super) fn text_pathspecs(sections: &[BinarySourceSection], relative: bool) -> Vec<String> {
    let magic = if relative {
        ":(literal)"
    } else {
        ":(top,literal)"
    };
    let mut specs = Vec::new();
    for path in sections.iter().flat_map(|section| &section.paths) {
        let spec = format!("{magic}{path}");
        if !specs.contains(&spec) {
            specs.push(spec);
        }
    }
    if specs.len() > MAX_PATHSPECS {
        specs.clear();
    }
    specs
}

/// `patch` with each of `sections` replaced by the section of `text_patch`
/// that has the same `diff --git` line, when that section is text.
pub(super) fn take_text_sections(
    patch: Vec<u8>,
    sections: &[BinarySourceSection],
    text_patch: &[u8],
) -> Vec<u8> {
    let text_sections = sections_by_header(text_patch);
    let mut spliced = Vec::with_capacity(patch.len());
    let mut copied = 0;
    for section in sections {
        let header = first_line(&patch[section.bytes.clone()]);
        let Some(text) = text_sections
            .iter()
            .find(|(candidate, _)| *candidate == header)
            .map(|(_, bytes)| &text_patch[bytes.clone()])
            .filter(|text| is_text_section(text))
        else {
            continue;
        };
        spliced.extend_from_slice(&patch[copied..section.bytes.start]);
        spliced.extend_from_slice(text);
        copied = section.bytes.end;
    }
    if copied == 0 {
        return patch;
    }
    spliced.extend_from_slice(&patch[copied..]);
    spliced
}

/// Each section of `patch`: from a `diff --git ` line to the next one. A
/// hunk body line begins with a space, `+`, `-` or `\` and a `--binary`
/// payload line holds no space, so only a section header begins this way.
fn sections(patch: &[u8]) -> Vec<Range<usize>> {
    let mut starts = Vec::new();
    let mut line_start = 0;
    while line_start < patch.len() {
        if patch[line_start..].starts_with(b"diff --git ") {
            starts.push(line_start);
        }
        line_start = patch[line_start..]
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(patch.len(), |offset| line_start + offset + 1);
    }
    starts
        .iter()
        .enumerate()
        .map(|(index, &start)| start..starts.get(index + 1).copied().unwrap_or(patch.len()))
        .collect()
}

fn sections_by_header(patch: &[u8]) -> Vec<(&[u8], Range<usize>)> {
    sections(patch)
        .into_iter()
        .map(|bytes| (first_line(&patch[bytes.clone()]), bytes))
        .collect()
}

fn first_line(section: &[u8]) -> &[u8] {
    section
        .split(|&byte| byte == b'\n')
        .next()
        .unwrap_or(section)
}

/// Whether `section` holds git's binary answer in place of hunks.
fn is_binary_rendered(section: &[u8]) -> bool {
    section
        .split(|&byte| byte == b'\n')
        .skip(1)
        .take_while(|line| !line.starts_with(b"@@ "))
        .any(|line| {
            line == b"GIT binary patch"
                || (line.starts_with(b"Binary files ") && line.ends_with(b" differ"))
        })
}

/// A section the loader may take in place of a binary one: hunks with no
/// NUL byte. Other bytes are not judged: git prints a Latin-1 source file as
/// text without the attribute, so it must be text with it.
fn is_text_section(section: &[u8]) -> bool {
    !is_binary_rendered(section) && !section.contains(&0)
}

/// The paths of a binary-rendered section for an analyzed file, or `None`
/// for any other section.
fn binary_source_paths(section: &[u8]) -> Option<Vec<String>> {
    if !is_binary_rendered(section) {
        return None;
    }
    // `core.quotePath=true` keeps every header line ASCII.
    let header_lines = section
        .split(|&byte| byte == b'\n')
        .take_while(|line| !line.starts_with(b"Binary files ") && *line != b"GIT binary patch")
        .map(std::str::from_utf8)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    if header_lines
        .iter()
        .any(|line| line.starts_with("deleted file mode "))
    {
        return None;
    }
    let renamed_from = header_lines
        .iter()
        .find_map(|line| parse_rename_from_path(line));
    let renamed_to = header_lines
        .iter()
        .find_map(|line| parse_rename_to_path(line));
    let (old, new) = match (renamed_from, renamed_to) {
        (Some(old), Some(new)) => (Some(old), new),
        _ => (None, parse_git_old_path(header_lines.first()?)?),
    };
    route(&new)?;
    old.iter()
        .chain(std::iter::once(&new))
        .map(|path| {
            let path = path.to_str()?;
            // The parser's paths use the platform separator; git takes `/`.
            Some(if cfg!(windows) {
                path.replace('\\', "/")
            } else {
                path.to_string()
            })
        })
        .collect()
}
