//! A project helper module that passes Testing Library's `renderHook` on
//! unchanged (RIPR-SPEC-0243 rule 30, #23712).
//!
//! `src/testing/test-utils.tsx` holding `export * from
//! '@testing-library/react'` is the setup Testing Library's own guide
//! recommends, and a test that imports `renderHook` from it calls the
//! library's function. This reads the helper as text and answers only when
//! that is provable: the name reaches the library through one `export *` or
//! one `export { renderHook } from`, and nothing in the helper, a mock
//! stand-in beside it, or another read source can put something else under
//! the name.

use super::render_hook_result::{aligned_mask, bare_occurrences, is_ident_char};
use super::*;
use std::collections::HashMap;

const NAME: &str = "renderHook";

const HELPER_EXTENSIONS: &[&str] = &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// `path` with `/` separators.
fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The one workspace file `specifier` names from `test_file`. `None` when it
/// names none, more than one (`helper.ts` beside `helper/index.ts`), or a
/// file outside the workspace.
fn helper_file(
    root: &Path,
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
    test_file: &Path,
    specifier: &str,
) -> Option<PathBuf> {
    let exists = |path: &Path| sources.contains_key(path) || root.join(path).is_file();
    if !(specifier.starts_with("./") || specifier.starts_with("../")) {
        return alias_map?.resolve(specifier).filter(|file| exists(file));
    }
    let base_text =
        super::setup_file_mocks::join_normalized(&slashed(test_file.parent()?), specifier)?;
    if base_text.is_empty() {
        return None;
    }
    let mut candidates = vec![PathBuf::from(&base_text)];
    for extension in HELPER_EXTENSIONS {
        candidates.push(PathBuf::from(format!("{base_text}.{extension}")));
        candidates.push(PathBuf::from(format!("{base_text}/index.{extension}")));
    }
    let mut found = candidates.into_iter().filter(|path| exists(path));
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// The quoted module specifier at the start of `raw`, without its quotes.
fn quoted_source(raw: &str) -> Option<&str> {
    let quote = raw.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let rest = &raw[1..];
    rest.find(quote).map(|end| &rest[..end])
}

/// The module `code` (comments and strings blanked in place over `text`)
/// re-exports `renderHook` from, when its export statements leave exactly
/// one answer: the only `export * from`, with the name spelled nowhere in
/// the file, or the only spelling of the name, in an `export { .. } from`.
fn reexport_source<'a>(text: &'a str, code: &str) -> Option<&'a str> {
    let mentions = bare_occurrences(code, NAME);
    let mut stars = Vec::new();
    let mut named = Vec::new();
    for (at, _) in code.match_indices("export") {
        let line_start = code[..at].rfind('\n').map_or(0, |newline| newline + 1);
        let statement_start =
            code[line_start..at].trim().is_empty() || code[..at].trim_end().ends_with([';', '}']);
        let rest = &code[at + "export".len()..];
        if !statement_start || rest.starts_with(is_ident_char) {
            continue;
        }
        let rest = rest.trim_start();
        if let Some(after_star) = rest.strip_prefix('*') {
            // `export * as ns from` binds a namespace, not the names.
            let Some(after_from) = after_star.trim_start().strip_prefix("from") else {
                continue;
            };
            let source = after_from.trim_start();
            stars.push(quoted_source(text.get(text.len() - source.len()..)?)?);
        } else if let Some(inside) = rest.strip_prefix('{') {
            let close = inside.find('}')?;
            if !inside[..close].split(',').any(|entry| entry.trim() == NAME) {
                continue;
            }
            let after_from = inside[close + 1..].trim_start().strip_prefix("from")?;
            let source = after_from.trim_start();
            named.push(quoted_source(text.get(text.len() - source.len()..)?)?);
        }
    }
    match (stars.as_slice(), named.as_slice(), mentions.len()) {
        ([source], [], 0) => Some(source),
        (_, [source], 1) => Some(source),
        _ => None,
    }
}

/// The word another source would spell to mock or map the helper: its file
/// stem, or its directory's name for an `index` module.
fn helper_word(file: &Path) -> Option<String> {
    let stem = file.file_stem()?.to_str()?;
    if stem != "index" {
        return Some(stem.to_string());
    }
    Some(file.parent()?.file_name()?.to_str()?.to_string())
}

/// `true` when `specifier`, imported by `test_file`, names a project module
/// that passes on the `renderHook` of one of `libraries` unchanged.
pub(super) fn passes_library_render_hook(
    root: &Path,
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
    test_file: &Path,
    specifier: &str,
    libraries: &[&str],
) -> bool {
    let Some(file) = helper_file(root, sources, alias_map, test_file, specifier) else {
        return false;
    };
    let Some(word) = helper_word(&file) else {
        return false;
    };
    let read;
    let text = match sources.get(&file) {
        Some(text) => text.as_str(),
        None => match super::bounded_read::read_config_capped(root, &root.join(&file)) {
            Ok(text) => {
                read = text;
                read.as_str()
            }
            Err(_) => return false,
        },
    };
    let Some(code) = aligned_mask(text) else {
        return false;
    };
    // The helper itself replaces or rebuilds what it exports.
    if ["mock(", "doMock(", "spyOn(", "exports", "require("]
        .iter()
        .any(|marker| code.contains(marker))
    {
        return false;
    }
    if !reexport_source(text, &code).is_some_and(|source| libraries.contains(&source)) {
        return false;
    }
    // A stand-in for the helper, or a source that mocks or maps it by name.
    let helper = slashed(&file);
    let stand_in = sources.keys().any(|path| {
        let path = slashed(path);
        path.contains("__mocks__/") && path.contains(&word)
    });
    let replaced_elsewhere = sources
        .iter()
        .any(|(path, source)| slashed(path) != helper && names_in_mock_or_mapping(source, &word));
    !stand_in && !replaced_elsewhere && !config_maps(root, test_file, &word)
}

/// `true` when `source` spells `word` in the module argument of a mock call,
/// or anywhere in a file that also sets a module mapping.
fn names_in_mock_or_mapping(source: &str, word: &str) -> bool {
    if !source.contains(word) {
        return false;
    }
    if ["moduleNameMapper", "alias"]
        .iter()
        .any(|marker| source.contains(marker))
    {
        return true;
    }
    ["mock(", "Mock(", "requireActual(", "importActual("]
        .iter()
        .any(|marker| {
            source.match_indices(marker).any(|(at, _)| {
                // The call's arguments, up to the end of its statement line
                // or the callback that follows the module name.
                let rest = &source[at + marker.len()..];
                let end = rest.find(['\n', '{']).unwrap_or(rest.len());
                let argument = &rest[..end];
                argument.contains(word) || !argument.trim_start().starts_with(['\'', '"'])
            })
        })
}

/// `true` when a runner or compiler config above the test spells `word`
/// next to a module mapping.
fn config_maps(root: &Path, test_file: &Path, word: &str) -> bool {
    let mut dir = test_file.parent();
    while let Some(current) = dir {
        let mapped = super::render_hook_result::MAPPING_CONFIGS
            .iter()
            .any(|name| {
                super::bounded_read::read_config_capped(root, &root.join(current).join(name))
                    .is_ok_and(|text| {
                        text.contains(word)
                            && ["moduleNameMapper", "alias", "paths"]
                                .iter()
                                .any(|marker| text.contains(marker))
                    })
            });
        if mapped {
            return true;
        }
        if current.as_os_str().is_empty() {
            break;
        }
        dir = current.parent();
    }
    false
}
