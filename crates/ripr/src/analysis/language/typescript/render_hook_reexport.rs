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

/// Testing Library packages that export no `renderHook`.
const COMPANION_PACKAGES: &[&str] = &["@testing-library/user-event", "@testing-library/jest-dom"];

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
        // Only a `paths` key of the root config, and only for a test no
        // nearer config governs: a package's own config may map the same
        // specifier to another file.
        let map = alias_map?;
        let governed_by_root = matches!(
            super::related_tests::importer_alias_map(map, root, test_file),
            super::related_tests::ImporterAliasMap::Root
        );
        if !(governed_by_root && map.has_tsconfig() && map.paths_key_matches(specifier)) {
            return None;
        }
        return map
            .resolve(specifier)
            .filter(|file| exists(file) && !has_platform_sibling(root, sources, file));
    }
    let base_text =
        super::setup_file_mocks::join_normalized(&slashed(test_file.parent()?), specifier)?;
    if base_text.is_empty() {
        return None;
    }
    let mut candidates = vec![PathBuf::from(&base_text)];
    // `./helpers.js` in a TypeScript project names `helpers.ts`.
    if let Some((stem, extension)) = base_text.rsplit_once('.')
        && ["js", "jsx", "mjs", "cjs"].contains(&extension)
    {
        for extension in HELPER_EXTENSIONS {
            let candidate = PathBuf::from(format!("{stem}.{extension}"));
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
    }
    for extension in HELPER_EXTENSIONS {
        candidates.push(PathBuf::from(format!("{base_text}.{extension}")));
        candidates.push(PathBuf::from(format!("{base_text}/index.{extension}")));
    }
    // A directory's `package.json` can name another entry than `index`.
    if exists(Path::new(&format!("{base_text}/package.json"))) {
        return None;
    }
    let mut found = candidates.into_iter().filter(|path| exists(path));
    let first = found.next()?;
    (found.next().is_none() && !has_platform_sibling(root, sources, &first)).then_some(first)
}

/// `true` when a platform variant of `file` (`helpers.ios.ts`,
/// `helpers.native.ts`) sits beside it: a React Native runner picks that one.
fn has_platform_sibling(root: &Path, sources: &HashMap<PathBuf, String>, file: &Path) -> bool {
    let text = slashed(file);
    let Some((stem, extension)) = text.rsplit_once('.') else {
        return true;
    };
    ["ios", "android", "native", "web", "windows", "macos"]
        .iter()
        .any(|platform| {
            let sibling = PathBuf::from(format!("{stem}.{platform}.{extension}"));
            sources.contains_key(&sibling) || root.join(&sibling).is_file()
        })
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
    // Packages whose every export has another name may be starred beside it.
    stars.retain(|source| !COMPANION_PACKAGES.contains(source));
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
    if ["spyOn(", "exports", "require(", "mock(", "mock.module"]
        .iter()
        .any(|marker| code.contains(marker))
        || mocked_modules(text).is_none_or(|modules| !modules.is_empty())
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
    let replaced_elsewhere = sources.iter().any(|(path, source)| {
        if slashed(path) == helper {
            return false;
        }
        // Bun's `mock.module(..)` is not read; any use keeps the test as
        // written.
        if source.contains("mock.module") || names_in_mock_or_mapping(source, &[&word, specifier]) {
            return true;
        }
        if !source.to_ascii_lowercase().contains("mock") {
            return false;
        }
        // Every module a mock call names must be provably another file.
        mocked_modules(source).is_none_or(|modules| {
            modules.into_iter().any(|module| {
                if libraries.contains(&module) {
                    return true;
                }
                let project_module = module.starts_with('.')
                    || alias_map.is_some_and(|map| map.paths_key_matches(module));
                project_module
                    && helper_file(root, sources, alias_map, path, module)
                        .is_none_or(|mocked| mocked == file)
            })
        })
    });
    !stand_in && !replaced_elsewhere && !config_maps(root, test_file, &[&word, specifier])
}

/// `true` when `source` spells one of `words` on a line that says `mock`, or on the
/// line after one (a mock call split before its module name), or anywhere in
/// a file that also sets a module mapping.
/// The module names `source` hands to module-mocking calls (`jest.mock`,
/// `vi.doMock`, `jest['mock']`, a destructured `doMock`, ..). `None` when one
/// of them is used any other way than called with a string literal as its
/// first argument, closed on its own line, or read as a mock function's
/// record: the module it replaces cannot be compared.
fn mocked_modules(source: &str) -> Option<Vec<&str>> {
    const MEMBERS: &[&str] = &["mock", "doMock", "unmock", "setMock", "unstable_mockModule"];
    let lower = source.to_ascii_lowercase();
    let mut modules = Vec::new();
    for (at, _) in lower.match_indices("mock") {
        let start = source[..at]
            .char_indices()
            .rev()
            .find(|(_, c)| !is_ident_char(*c))
            .map_or(0, |(before, c)| before + c.len_utf8());
        let end = source[at..]
            .find(|c: char| !is_ident_char(c))
            .map_or(source.len(), |after| at + after);
        let Some(name) = source.get(start..end) else {
            continue;
        };
        if !MEMBERS.contains(&name) {
            continue;
        }
        let before = source[..start]
            .trim_end_matches(['\'', '"', '`'])
            .trim_end();
        let member = before.ends_with(['.', '[']);
        let rest = source[end..].trim_start_matches(['\'', '"', '`', ']', ' ']);
        if !member {
            // A bare `mock(..)` is anyone's function; the other names are
            // the runner's when called.
            if name != "mock" && rest.starts_with('(') {
                modules.push(string_argument(rest)?);
            }
            continue;
        }
        // `fn.mock.calls` reads a mock function's record.
        // `fn.mock.calls`, `spy.mock?.calls` and `expect(spy.mock)` read a
        // mock function's record.
        let record_read = rest.starts_with('.')
            || rest.starts_with(')')
            || (rest.starts_with("?.") && !rest.starts_with("?.("));
        // The runner's own member is never a record, and a record has no
        // `call`, `apply` or `bind`.
        let receiver = before.trim_end_matches(['?', '.']);
        let on_runner = ["jest", "vi", "vitest"].iter().any(|runner| {
            receiver
                .strip_suffix(runner)
                .is_some_and(|outer| !outer.ends_with(is_ident_char))
        });
        let invoked = ["call", "apply", "bind"].iter().any(|method| {
            rest.trim_start_matches(['?', '.'])
                .strip_prefix(method)
                .is_some_and(|after| !after.starts_with(is_ident_char))
        });
        if name == "mock" && record_read && !before.ends_with('[') && !on_runner && !invoked {
            continue;
        }
        let rest = rest.strip_prefix("?.").unwrap_or(rest);
        let rest = rest
            .strip_prefix('<')
            .and_then(|generic| generic.split_once('>'))
            .map_or(rest, |(_, after)| after.trim_start_matches(' '));
        modules.push(string_argument(rest)?);
    }
    Some(modules)
}

/// The string literal that is the first argument of the call `rest` opens
/// with, after any line breaks, closed on its own line.
fn string_argument(rest: &str) -> Option<&str> {
    let argument = rest.strip_prefix('(')?.trim_start();
    let line = argument.lines().next()?;
    let quote = line.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    line[1..].find(quote).map(|close| &line[1..1 + close])
}

fn names_in_mock_or_mapping(source: &str, words: &[&str]) -> bool {
    // A mock call whose module is not a string on its own line or the next
    // cannot be compared with the helper.
    if !words.iter().any(|word| source.contains(word)) {
        return false;
    }
    if ["moduleNameMapper", "alias"]
        .iter()
        .any(|marker| source.contains(marker))
    {
        return true;
    }
    let says_mock = |line: &str| {
        let lower = line.to_ascii_lowercase();
        lower.contains("mock") || lower.contains("actual") || lower.contains("stub")
    };
    let mut previous_says_mock = false;
    for line in source.lines() {
        let this_says_mock = says_mock(line);
        if words.iter().any(|word| line.contains(word)) && (this_says_mock || previous_says_mock) {
            return true;
        }
        if !line.trim().is_empty() {
            // Only a call left open carries over to the next line.
            previous_says_mock = this_says_mock && line.trim_end().ends_with(['(', ',']);
        }
    }
    false
}

/// `true` when a runner or compiler config above the test spells `word`
/// next to a module mapping.
fn config_maps(root: &Path, test_file: &Path, words: &[&str]) -> bool {
    let mut dir = test_file.parent();
    while let Some(current) = dir {
        let mapped = super::render_hook_result::MAPPING_CONFIGS
            .iter()
            .any(|name| {
                super::bounded_read::read_config_capped(root, &root.join(current).join(name))
                    .is_ok_and(|text| {
                        words.iter().any(|word| text.contains(word))
                            && ["moduleNameMapper", "alias"]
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
