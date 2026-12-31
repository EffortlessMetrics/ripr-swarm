//! #14116: an `include!` of build-script output, and what it can reach.
//!
//! `include!(concat!(env!("OUT_DIR"), "/x.rs"))` pastes a file the package's
//! own build script wrote, so the text belongs to that package's crates. It
//! moves a file of the repository into another crate only when it holds a
//! `#[path]` or an `include!` of its own, and then some Rust source writes
//! those words from a string. When no source does, the paste is charged to
//! the package that holds it, and every other package keeps its placement.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::{RustIndex, mask_comments_and_strings, unseen_member, whole_word_offsets};
use crate::analysis::extract::string_literal_spans;
use crate::analysis::workspace::package_root;

/// What the sources read so far say about build output.
#[derive(Default)]
pub(super) struct BuildOutput {
    /// Some source includes build output.
    pub(super) read: bool,
    /// Some source may write a `#[path]` or an `include!` into it.
    pub(super) writes_mounts: bool,
}

/// Whether `call` is exactly an `include!` of
/// `concat!(env!("OUT_DIR"), "literal", ..)` whose literals never climb.
pub(super) fn includes_build_output(call: &str) -> bool {
    let spans = string_literal_spans(call);
    let Some(((open, close, false), names)) = spans.split_first() else {
        return false;
    };
    if call.get(open + 1..*close) != Some("OUT_DIR")
        || names.is_empty()
        || names.iter().any(|(open, close, raw)| {
            *raw || call
                .get(open + 1..*close)
                .is_none_or(|name| name.contains("..") || name.contains('\\'))
        })
    {
        return false;
    }
    // The code around the literals, each literal written as `""`.
    let mut code = String::new();
    let mut from = 0;
    for (open, close, _) in &spans {
        code.push_str(&call[from..=*open]);
        from = *close;
    }
    code.push_str(&call[from..]);
    code.retain(|ch| !ch.is_whitespace());
    let Some(rest) = code.strip_prefix("include!(concat!(env!(\"\")") else {
        return false;
    };
    let literals = ",\"\"".repeat(names.len());
    rest.strip_prefix(literals.as_str())
        .is_some_and(|tail| matches!(tail, "))" | ",))" | "),)" | ",),)" | "));" | ",));"))
}

/// The text of the macro call whose name starts at byte `start` of `source`,
/// through the bracket that closes it. `masked` is `source` with comments and
/// strings blanked at the same offsets.
pub(super) fn call_text<'a>(source: &'a str, masked: &str, start: usize) -> Option<&'a str> {
    let mut depth = 0usize;
    for (at, ch) in masked.get(start..)?.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return source.get(start..=start + at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether `source` holds a string that may spell a `#[path]`, a `cfg_attr`
/// that names one or an `include!`, or spells a `#[path]` through macro tokens (`quote!`), so
/// it may write a file that mounts another. `include_str!` and
/// `include_bytes!` mount nothing.
pub(super) fn may_write_mounts(source: &str) -> bool {
    if !["path", "cfg_attr", "include"]
        .iter()
        .any(|word| source.contains(word))
    {
        return false;
    }
    let in_a_string = string_literal_spans(source)
        .into_iter()
        .any(|(open, close, _)| {
            source.get(open + 1..close).is_some_and(|text| {
                let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
                string_may_choose_path(&compact)
                    || compact.contains("include!")
                    || compact.split("[path").skip(1).any(may_go_on_as_path)
            })
        });
    in_a_string || {
        let masked = mask_comments_and_strings(source);
        whole_word_offsets(&masked, "quote")
            .into_iter()
            .chain(whole_word_offsets(&masked, "quote_spanned"))
            .chain(whole_word_offsets(&masked, "parse_quote"))
            .filter(|start| is_macro_call(&masked, *start))
            .filter_map(|start| call_text(&masked, &masked, start))
            .any(|tokens| {
                let compact: String = tokens.chars().filter(|ch| !ch.is_whitespace()).collect();
                compact.contains("[path=")
                    || compact.contains("include!")
                    || tokens_may_choose_path(&compact, tokens)
            })
    }
}

/// Whether an attribute that starts `[path` may go on with `rest`, the text of
/// the string after it: the string ends there, or `=`, an escape or a format
/// placeholder follows. A name or `:` (`def f [path: string]`) ends that.
fn may_go_on_as_path(rest: &str) -> bool {
    !rest.starts_with(|ch: char| ch.is_alphanumeric() || "_:,.;-])".contains(ch))
}

/// Whether the word at byte `start` of `masked` is followed by `!`, so
/// `use quote::quote;` calls nothing (#23285).
fn is_macro_call(masked: &str, start: usize) -> bool {
    masked.get(start..).is_some_and(|rest| {
        rest.trim_start_matches(|ch: char| ch.is_alphanumeric() || ch == '_')
            .trim_start()
            .starts_with('!')
    })
}

/// Whether the string `text`, without its whitespace, may spell a `cfg_attr`
/// that names a `path` (#23285): its arguments say so, hold an escape or a format
/// placeholder, or go on past the string.
fn string_may_choose_path(text: &str) -> bool {
    text.match_indices("cfg_attr").any(|(at, word)| {
        let rest = &text[at + word.len()..];
        match rest.chars().next() {
            None => text[..at].ends_with('['),
            Some('(') => call_text(rest, rest, 0).is_none_or(|arguments| {
                ["path", "{", "\\"]
                    .iter()
                    .any(|part| arguments.contains(part))
            }),
            Some(next) => "/\\{".contains(next),
        }
    })
}

/// Whether a `cfg_attr` among the quoted `tokens` (`compact` without their
/// whitespace) may name a `path` (#23285). It does so in place, or through an
/// interpolated `#attribute` where the tokens also hold the `mod` it is for.
fn tokens_may_choose_path(compact: &str, tokens: &str) -> bool {
    compact.match_indices("cfg_attr(").any(|(at, _)| {
        call_text(compact, compact, at).is_none_or(|call| {
            call.contains("path=")
                || (call.contains('#') && !whole_word_offsets(tokens, "mod").is_empty())
        })
    })
}

/// #14116: every crate root of the package whose file `parent` includes its
/// build output, or `None` when a crate of another package compiles `parent`,
/// no known crate does, or a source of the package may write a mount. The
/// output may define any macro for its own crate, so the whole package loses
/// placement and no other does.
pub(super) fn build_output_roots(index: &RustIndex, parent: &Path) -> Option<BTreeSet<PathBuf>> {
    let package = package_root(parent)?;
    let in_package = |path: &Path| package_root(path).as_ref() == Some(&package);
    let compiled_by = index.execution_context(parent)?.roots;
    if compiled_by.is_empty() || !compiled_by.iter().all(|root| in_package(root)) {
        return None;
    }
    let workspace = &index.workspace_authority.as_ref()?.root;
    if unseen_member::package_may_write_mounts(&workspace.join(&package)) {
        return None;
    }
    Some(
        index
            .files()
            .iter()
            .filter(|(path, _)| in_package(path))
            .filter_map(|(path, _)| index.execution_context(path))
            .flat_map(|context| context.roots)
            .collect(),
    )
}

#[cfg(test)]
mod tests;
