//! #20827: a deleted free function that a test still calls.
//!
//! The removed lines have no owner in the current tree, so they read "no
//! test path" or "unclear", and a reader takes the deletion for safe while
//! the test that names the function no longer builds. This names that test.
//! The class stays what it was: nothing here grades a test.

use crate::analysis::diff::{ChangedFile, reconstruct_old_source};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{RustIndex, TestFact};
use crate::analysis::rust_index::find_file_facts;
use crate::analysis::syntax::rust_nesting_refusal;
use crate::domain::{Finding, REMOVED_FUNCTION_STILL_CALLED, SourceCurrentness, StopReason};
use std::collections::BTreeSet;

/// A free function the diff removed whole.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RemovedFunction {
    name: String,
    lines: std::ops::RangeInclusive<usize>,
}

/// Name the test that still calls the function `finding`'s removed line stood
/// in. Off for a partial index, a function another file still defines, and a
/// name the diff brings back in another way.
pub(in crate::analysis) fn name_test_calling_removed_function(
    finding: &mut Finding,
    index: &RustIndex,
    changed: &ChangedFile,
    workspace_complete: bool,
) {
    if finding.source_currentness != SourceCurrentness::BaseDeleted || !workspace_complete {
        return;
    }
    let Some(line) = finding.base_line else {
        return;
    };
    let Some(name) = removed_function_at(line, changed, index) else {
        return;
    };
    let mut callers = index
        .tests()
        .iter()
        .filter(|test| calls(test, &name) && names_workspace_function(test, &name, index));
    let Some(first) = callers.next() else {
        return;
    };
    let more = match callers.count() {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    finding.missing.insert(
        0,
        format!(
            "`{name}`{REMOVED_FUNCTION_STILL_CALLED}`{}` ({}:{}){more} still calls it; update or delete that call",
            first.name,
            first.file.to_string_lossy().replace('\\', "/"),
            first.start_line
        ),
    );
    // The line was inside an ordinary function, on the old side.
    let class = finding.class.clone();
    finding
        .stop_reasons
        .retain(|reason| *reason != StopReason::NoChangedRustLine);
    super::ensure_unknown_stop_reason(&class, &mut finding.stop_reasons);
}

fn removed_function_at(line: usize, changed: &ChangedFile, index: &RustIndex) -> Option<String> {
    let current = &find_file_facts(index, &changed.path)?.source;
    let old = reconstruct_old_source(current, changed)?;
    let removed: BTreeSet<usize> = changed.removed_lines.iter().map(|line| line.line).collect();
    let function = free_functions(&old)
        .into_iter()
        .find(|function| function.lines.contains(&line))?;
    let gone = function.lines.clone().all(|line| removed.contains(&line))
        && !index
            .functions()
            .iter()
            .any(|current| current.name == function.name)
        && !changed
            .added_lines
            .iter()
            .any(|line| words(&line.text).any(|word| word == function.name))
        && !index.files().values().any(|file| {
            reexports(&file.source, &function.name)
                || may_define_unseen(&file.source, &function.name)
        });
    gone.then_some(function.name)
}

/// Top-level and module-level `fn` items of `source` with a body, not the
/// methods of an `impl` or `trait` and not a `fn` nested in another. None for
/// a source nested too deep to parse.
fn free_functions(source: &str) -> Vec<RemovedFunction> {
    use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxKind, ast, ast::HasName};
    if rust_nesting_refusal(source).is_some() {
        return Vec::new();
    }
    let line_of = |offset: usize| {
        source
            .get(..offset)
            .map_or(0, |before| before.matches('\n').count() + 1)
    };
    SourceFile::parse(source, Edition::CURRENT)
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function.body().is_some()
                && function.syntax().ancestors().skip(1).all(|node| {
                    matches!(
                        node.kind(),
                        SyntaxKind::SOURCE_FILE | SyntaxKind::MODULE | SyntaxKind::ITEM_LIST
                    )
                })
        })
        .filter_map(|function| {
            let start = function.fn_token()?.text_range().start();
            let end = function.syntax().text_range().end();
            Some(RemovedFunction {
                name: function.name()?.text().trim_start_matches("r#").to_string(),
                lines: line_of(usize::from(start))..=line_of(usize::from(end)),
            })
        })
        .collect()
}

/// Whether `source` may define `name` where no reader sees it: through an
/// included file, or an item macro that is given the name. A file nested too
/// deep to parse may.
fn may_define_unseen(source: &str, name: &str) -> bool {
    use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxKind, ast};
    if source.contains("include!") && mask_comments_and_strings(source).contains("include!") {
        return true;
    }
    source.contains(name)
        && source.contains('!')
        && (rust_nesting_refusal(source).is_some()
            || SourceFile::parse(source, Edition::CURRENT)
                .tree()
                .syntax()
                .descendants()
                .filter_map(ast::MacroCall::cast)
                .filter(|call| {
                    call.syntax().parent().is_some_and(|parent| {
                        matches!(
                            parent.kind(),
                            SyntaxKind::SOURCE_FILE
                                | SyntaxKind::ITEM_LIST
                                | SyntaxKind::MACRO_STMTS
                                | SyntaxKind::STMT_LIST
                        )
                    })
                })
                .any(|call| {
                    words(&mask_comments_and_strings(
                        &call.syntax().text().to_string(),
                    ))
                    .any(|word| word == name)
                }))
}

/// Whether `test` calls a free function `name` that it does not bind itself.
/// A method call is another function.
fn calls(test: &TestFact, name: &str) -> bool {
    test.body.contains(name)
        && !crate::analysis::extract::test_binds_an_asserted_or_every_call(test, name)
        && !test.body.contains("stringify!")
        && !call_paths(&test.body, name).is_empty()
}

/// Whether `code` spells `name` anywhere but in front of `(` or in a `use`.
/// That covers every local binding of the name: a closure parameter, a
/// pattern, a `const`, a macro argument. A tuple struct or a nested function
/// is written in front of `(` and is told by the keyword.
fn binds_or_passes(code: &str, name: &str) -> bool {
    code.split_inclusive(';').any(|statement| {
        statement.match_indices(name).any(|(at, _)| {
            let before = statement.get(..at).unwrap_or_default();
            // A `use` may follow the brace that opens the test:
            // `fn t() { use shop::tax;`. It runs to the `;`.
            if words(before).any(|word| word == "use") {
                return false;
            }
            let after = statement.get(at + name.len()..).unwrap_or_default();
            let whole_word = !before.ends_with(is_word) && !after.starts_with(is_word);
            let keyword = before
                .trim_end()
                .rsplit(|ch: char| !is_word(ch))
                .next()
                .unwrap_or_default();
            whole_word
                && (!after.trim_start().starts_with('(') || matches!(keyword, "struct" | "fn"))
        })
    })
}

/// Functions every file has without an import. A glob import of the removed
/// function hid them, and its removal gives the call back to them.
const PRELUDE_FUNCTIONS: [&str; 5] = ["align_of", "align_of_val", "drop", "size_of", "size_of_val"];

/// The path in front of each `name(` call in `body`: empty for a bare call,
/// `["billing", "tax"]`-style leading segments for a qualified one.
fn call_paths(body: &str, name: &str) -> Vec<Vec<String>> {
    let code = mask_comments_and_strings(body);
    code.match_indices(name)
        .filter_map(|(at, _)| {
            let before = code.get(..at)?;
            let after = code.get(at + name.len()..)?;
            if !after.trim_start().starts_with('(') {
                return None;
            }
            let path_start = before
                .rfind(|ch: char| !(is_word(ch) || ch == ':'))
                .map_or(0, |last| {
                    last + before[last..].chars().next().map_or(1, char::len_utf8)
                });
            let path = before.get(path_start..)?;
            let lead = before.get(..path_start)?.trim_end();
            if lead.ends_with('.') || lead.ends_with('#') || lead.ends_with("fn") {
                return None;
            }
            if path.is_empty() {
                return Some(Vec::new());
            }
            let segments = path.strip_suffix("::")?;
            Some(segments.split("::").map(str::to_string).collect())
        })
        .collect()
}

/// Whether some call in `test` can only mean a function of this workspace:
/// the call's path or the import behind it starts at a workspace crate,
/// `crate`, `super` or `self`. A name imported from another crate, or from
/// nowhere this can see, is not the removed function.
fn names_workspace_function(test: &TestFact, name: &str, index: &RustIndex) -> bool {
    let Some(file) = find_file_facts(index, &test.file) else {
        return false;
    };
    let own = |segment: &str| {
        matches!(segment, "crate" | "super" | "self")
            || index.root_library_name.as_deref() == Some(segment)
            || index.workspace_member_crates().contains(segment)
    };
    let masked = mask_comments_and_strings(&file.source);
    let imports: Vec<&str> = masked
        .split(';')
        .filter_map(|statement| {
            let at = statement.rfind("use ")?;
            let starts_word = statement
                .get(..at)?
                .chars()
                .next_back()
                .is_none_or(|ch| !is_word(ch));
            starts_word
                .then(|| statement.get(at + 4..))
                .flatten()
                .map(str::trim)
        })
        .collect();
    let from_own = |import: &str| words(import).find(|word| !word.is_empty()).is_some_and(own);
    // `Config::default()` calls the type's function, not a free one.
    let modules = |path: &[String]| {
        path.iter()
            .all(|segment| !segment.starts_with(char::is_uppercase))
    };
    let renames_a_type = |import: &&str, word: &str| {
        let words: Vec<&str> = words(import).filter(|word| !word.is_empty()).collect();
        words.windows(3).any(|part| {
            part[1] == "as" && part[2] == word && part[0].starts_with(char::is_uppercase)
        })
    };
    let bound_beside = binds_or_passes(&mask_comments_and_strings(&test.body), name)
        || words(&masked)
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .windows(2)
            .any(|pair| matches!(pair[0], "const" | "static" | "struct") && pair[1] == name);
    let imported = |word: &str| {
        let mut naming = imports
            .iter()
            .filter(|import| words(import).any(|other| other == word))
            .peekable();
        naming
            .peek()
            .is_some()
            .then(|| naming.all(|import| from_own(import) && !renames_a_type(import, word)))
    };
    call_paths(&test.body, name)
        .iter()
        .any(|path| match path.first() {
            Some(first) => modules(path) && (own(first) || imported(first) == Some(true)),
            None if bound_beside => false,
            None => imported(name).unwrap_or_else(|| {
                !PRELUDE_FUNCTIONS.contains(&name)
                    && imports.iter().any(|i| i.contains('*') && from_own(i))
            }),
        })
}

/// Whether `source` re-exports something as `name`, possibly from a crate the
/// index does not hold, or has a macro that spells a function of that name.
fn reexports(source: &str, name: &str) -> bool {
    source.contains(name)
        && source.lines().any(|line| {
            let words: Vec<&str> = words(line).filter(|word| !word.is_empty()).collect();
            let used = words.first() == Some(&"pub") && words.contains(&"use");
            (used && words.contains(&name)) || words.windows(2).any(|pair| pair == ["fn", name])
        })
}

fn words(code: &str) -> impl Iterator<Item = &str> {
    code.split(|ch: char| !is_word(ch))
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod tests;
