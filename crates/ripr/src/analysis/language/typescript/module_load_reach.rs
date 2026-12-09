//! A module-scope value whose module a test loads for its side effect
//! (#17558).
//!
//! ```js
//! // src/scripts/cli.js
//! const watch = !args.includes('--updateSnapshot') ? ['--watch'] : []
//! require('../runner').run([...watch, ...args])
//!
//! // src/__tests__/script.test.js
//! test('does not watch with --updateSnapshot', () => {
//!   require('../scripts/cli')
//!   expect(require('../runner').run).toHaveBeenCalledWith(['--updateSnapshot'])
//! })
//! ```
//!
//! No test names `watch`, so no relation is found, but the test runs the
//! changed initializer by loading its module. The adapter does not trace
//! code that runs at load to the test's assertions, so an empty relation set
//! says nothing either way: the finding is `static_unknown`, not the
//! confident `no_static_path`.
//!
//! The read is narrow. Only a `ModuleFunction` owner (a module-scope value
//! whose initializer is not a function, so it runs at load) counts, and only a
//! load whose purpose is the effect: a literal `require("..")` or
//! `import("..")` call in the test body, or a bare `import ".."` in the test
//! file, that resolves to the owner's module. A named import that only reads
//! another export keeps today's reading. A test file that mocks the owner's
//! module loads the mock, so it does not count.

use super::*;

/// The first test that loads `owner`'s module for its side effect, with the
/// loading spelling to name in the limitation. `None` for any owner that is
/// not a module-scope value.
pub(crate) fn test_loading_owner_module<'t>(
    owner: &TypeScriptOwner,
    all_tests: &'t [TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<(&'t TypeScriptTest, String)> {
    if owner.owner_kind != OwnerKind::ModuleFunction || owner.class_name.is_some() {
        return None;
    }
    let resolves = |test: &TypeScriptTest, specifier: &str| {
        let import = TypeScriptImport {
            source: specifier.to_string(),
            imported: None,
            local: String::new(),
            namespace: false,
        };
        import_source_matches_owner(&import, &test.file, owner, alias_map, workspace_root)
    };
    all_tests.iter().find_map(|test| {
        if test
            .mocks_in_file
            .iter()
            .any(|mocked| resolves(test, mocked))
        {
            return None;
        }
        let body_load = load_call_specifiers(&test.body_text)
            .into_iter()
            .find(|(_, specifier)| resolves(test, specifier))
            .map(|(call, specifier)| format!("{call}(\"{specifier}\")"));
        let bare_import = || {
            test.imports_in_file
                .iter()
                .find(|import| {
                    import.imported.is_none() && !import.namespace && resolves(test, &import.source)
                })
                .map(|import| format!("import \"{}\"", import.source))
        };
        body_load
            .or_else(bare_import)
            .map(|spelling| (test, spelling))
    })
}

/// The `limitation` line for a module-scope value whose module a test loads.
pub(crate) fn module_load_missing(
    owner: &TypeScriptOwner,
    test: &TypeScriptTest,
    spelling: &str,
) -> String {
    format!(
        "`{}` is a module-scope value that runs when its module loads, and test `{}` loads that module with `{}`; ripr does not follow code that runs at load into the test's assertions, so whether the test observes this change is not established either way.",
        owner.name, test.name, spelling
    )
}

/// Literal `require("..")` and `import("..")` calls in `body`, as
/// `(call, specifier)`.
pub(crate) fn load_call_specifiers(body: &str) -> Vec<(&'static str, String)> {
    let bytes = body.as_bytes();
    let mut found = Vec::new();
    for call in ["require", "import"] {
        for (at, _) in body.match_indices(call) {
            let before_ok = at == 0 || !is_name_byte(bytes[at - 1]) && bytes[at - 1] != b'.';
            let after = at + call.len();
            if !before_ok || bytes.get(after).copied().is_some_and(is_name_byte) {
                continue;
            }
            let Some(rest) = body.get(after..).map(str::trim_start) else {
                continue;
            };
            let Some(rest) = rest.strip_prefix('(').map(str::trim_start) else {
                continue;
            };
            let Some(quote) = rest
                .chars()
                .next()
                .filter(|c| matches!(c, '"' | '\'' | '`'))
            else {
                continue;
            };
            let Some(inner) = rest.get(1..) else {
                continue;
            };
            let Some(end) = inner.find(quote) else {
                continue;
            };
            let specifier = &inner[..end];
            let closes = inner
                .get(end + 1..)
                .is_some_and(|tail| tail.trim_start().starts_with(')'));
            if closes && !specifier.is_empty() && !specifier.contains("${") {
                found.push((call, specifier.to_string()));
            }
        }
    }
    found
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}
