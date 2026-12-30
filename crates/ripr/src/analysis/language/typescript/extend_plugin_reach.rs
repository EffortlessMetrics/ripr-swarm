//! A default-export plugin invoked from the test file (`extend(plugin, Cls)`,
//! `dayjs.extend(plugin)`) and exercised through a prototype method the plugin
//! installs (#20491).
//!
//! The plugin call runs at file top level, not inside the test callback, so
//! relation arms that only read `body_text` miss it. The default export is
//! also not called as `local(...)`, so import-call arms miss it too. Credit when
//! the file passes the default import as a call argument and the test calls an
//! instance method name written on `*.prototype` inside the default export.

use super::*;
use std::collections::BTreeSet;

/// `true` when `test` registers `owner`'s default export and calls a prototype
/// method the export installs.
pub(crate) fn default_export_installed_by_test(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    if !owner.exported_as_default
        || owner.name != "default"
        || owner.commonjs_whole_function
        || !matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction | OwnerKind::Component
        )
    {
        return false;
    }
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    let methods = prototype_methods_installed_by_default_export(source);
    if methods.is_empty() {
        return false;
    }
    if test_mocks_owner_module(test, owner, alias_map, workspace_root) {
        return false;
    }
    let file_body = test.masked_file_text.first().map_or("", String::as_str);
    if file_body.is_empty() {
        return false;
    }
    let execution = test.execution_body();
    test.imports_in_file.iter().any(|import| {
        import.imported.as_deref() == Some("default")
            && !import.namespace
            && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
            && default_import_passed_as_call_argument(file_body, &import.local)
            && methods
                .iter()
                .any(|method| receiver_calls_member(execution, method))
    })
}

/// Method names assigned on any `*.prototype.NAME` inside a default-export
/// plugin body.
pub(crate) fn prototype_methods_installed_by_default_export(source: &str) -> Vec<String> {
    let mut methods = BTreeSet::new();
    let mut from = 0usize;
    while let Some(rel) = source[from..].find(".prototype.") {
        let at = from + rel + ".prototype.".len();
        from = at;
        let rest = &source[at..];
        let end = rest
            .find(|ch: char| !is_javascript_identifier_char(ch))
            .unwrap_or(rest.len());
        if end == 0 {
            continue;
        }
        let name = &rest[..end];
        if is_safe_javascript_identifier(name) {
            methods.insert(name.to_string());
        }
    }
    methods.into_iter().collect()
}

/// The default-import local appears as a non-spread argument of a call anywhere
/// in the masked file text (`extend(between, Box)`, `dayjs.extend(between)`).
pub(crate) fn default_import_passed_as_call_argument(masked_file: &str, local: &str) -> bool {
    if !is_safe_javascript_identifier(local) {
        return false;
    }
    let mut from = 0usize;
    while let Some(open) = masked_file[from..].find('(') {
        let at = from + open;
        from = at + 1;
        if at > 0
            && masked_file
                .as_bytes()
                .get(at.saturating_sub(1))
                .is_some_and(|b| *b == b'.')
        {
            continue;
        }
        let rest = masked_file[at + 1..].trim_start();
        if rest.starts_with(local)
            && rest[local.len()..]
                .chars()
                .next()
                .is_some_and(|ch| ch == ',' || ch == ')')
            && !line_prefix_looks_like_comment_or_string(masked_file, at)
            && !inside_block_comment(masked_file, at)
        {
            return true;
        }
    }
    false
}

/// A call `receiver.METHOD(` with whole-identifier boundaries on `METHOD`.
pub(crate) fn receiver_calls_member(body: &str, member: &str) -> bool {
    if !is_safe_javascript_identifier(member) {
        return false;
    }
    let needle = format!(".{member}(");
    body.match_indices(needle.as_str()).any(|(idx, _)| {
        has_member_call_boundary(body, idx)
            && !line_prefix_looks_like_comment_or_string(body, idx)
            && !inside_block_comment(body, idx)
    })
}

#[cfg(test)]
#[path = "extend_plugin_reach/tests.rs"]
mod tests;
