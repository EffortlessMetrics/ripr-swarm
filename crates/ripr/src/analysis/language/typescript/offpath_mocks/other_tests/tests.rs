#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::{
    auto_import_module_path, bare_module, manual_mock_keys, manual_mock_specifiers,
    module_keys_for_workspace_files, module_path, page_middleware_names, parse_auto_import_aliases,
    plugin_component_registrations, preset_index_in_workspace, setup_files_from_bindings,
    strip_string_literal,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[test]
fn plugin_component_registration_reads_alias_and_binding() {
    let source = r#"import Panel from '../components/Panel.vue'
export default defineNuxtPlugin((nuxtApp) => {
  nuxtApp.vueApp.component('FancyCounter', Panel)
})
"#;
    let pairs = plugin_component_registrations(source);
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].0, "FancyCounter");
    assert_eq!(pairs[0].1, "Panel");
}

#[test]
fn setup_files_follows_a_local_binding() {
    let source =
        "const files = ['./src/start.ts'];\nexport default { test: { setupFiles: files } }\n";
    assert_eq!(
        setup_files_from_bindings(source),
        vec!["./src/start.ts".to_string()]
    );
}

#[test]
fn manual_mock_specifiers_skip_factories() {
    let source =
        "import { vi } from 'vitest'\nvi.mock('../src/api')\nvi.mock('../src/other', () => ({}))\n";
    let mocks = manual_mock_specifiers(source);
    assert_eq!(mocks, vec!["../src/api".to_string()]);
}

#[test]
fn manual_mock_specifiers_skip_async_function_and_binding_factories() {
    let source = r#"import { vi } from 'vitest'
vi.mock('../src/api')
vi.mock('../src/one', async () => ({}))
vi.mock('../src/two', function () { return {} })
vi.mock('../src/three', factory)
"#;
    let mocks = manual_mock_specifiers(source);
    assert_eq!(mocks, vec!["../src/api".to_string()]);
}

#[test]
fn manual_mock_keys_find_adjacent_mock_files() {
    let mut texts = HashMap::new();
    texts.insert(
        "src/__mocks__/api".to_string(),
        (PathBuf::from("src/__mocks__/api.ts"), Cow::Borrowed("")),
    );
    assert_eq!(
        manual_mock_keys(&texts, "src/api"),
        vec!["src/__mocks__/api".to_string()]
    );
}

#[test]
fn page_middleware_names_reads_string_literals() {
    let source = "definePageMeta({ middleware: 'first-visit' })\n";
    assert_eq!(
        page_middleware_names(source),
        vec!["first-visit".to_string()]
    );
}

#[test]
fn parse_auto_import_aliases_reads_preset_style_imports() {
    let text = "export default { plugins: [] }\nimports: [{ from: './src/help', imports: [['bumped', 'presetTally']] }]\n";
    let aliases = parse_auto_import_aliases(text);
    let targets = aliases
        .get("presetTally")
        .map(Vec::as_slice)
        .unwrap_or_default();
    assert_eq!(targets, ["src/help"]);
}

#[test]
fn preset_index_in_workspace_finds_hyphenated_package_names() {
    let dir = std::env::temp_dir().join(format!("ripr-preset-index-{}", std::process::id()));
    let _ = fs::create_dir_all(dir.join("packages/acme-vitest-preset"));
    let _ = fs::write(dir.join("packages/acme-vitest-preset/index.ts"), "");
    let path = preset_index_in_workspace(&dir, "acme-vitest-preset");
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        path,
        Some(PathBuf::from("packages/acme-vitest-preset/index.ts"))
    );
}

#[test]
fn parse_auto_import_aliases_maps_config_names() {
    let text = r#"import AutoImport from 'unplugin-auto-import/vite'
export default {
  plugins: [
    AutoImport({
      imports: [{ from: './src/help', imports: [['bumped', 'tally']] }],
    }),
  ],
}
"#;
    let aliases = parse_auto_import_aliases(text);
    let targets = aliases.get("tally").map(Vec::as_slice).unwrap_or_default();
    assert_eq!(targets, ["src/help"]);
}

#[test]
fn auto_import_module_path_trims_relative_prefixes() {
    assert_eq!(auto_import_module_path("./src/help.ts"), "src/help");
}

#[test]
fn strip_string_literal_reads_quoted_tokens() {
    assert_eq!(
        strip_string_literal("'first-visit'"),
        Some("first-visit".to_string())
    );
    assert_eq!(strip_string_literal("'"), None);
}

#[test]
fn preset_index_in_workspace_rejects_escape_attempts() {
    let dir = std::env::temp_dir().join(format!("ripr-preset-escape-{}", std::process::id()));
    let _ = fs::create_dir_all(dir.join("packages/safe"));
    let _ = fs::write(dir.join("packages/safe/index.ts"), "");
    assert_eq!(preset_index_in_workspace(&dir, "../safe"), None);
    assert_eq!(preset_index_in_workspace(&dir, "/etc/passwd"), None);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn parse_auto_import_aliases_indexes_local_binding_and_later_tuples() {
    let text = r#"imports: [{
      from: './src/sum',
      imports: [
        ['default', 'useSum'],
        ['bumped', 'tally'],
      ],
    }]
"#;
    let aliases = parse_auto_import_aliases(text);
    assert_eq!(
        aliases.get("useSum").map(Vec::as_slice).unwrap_or_default(),
        ["src/sum"]
    );
    assert_eq!(
        aliases.get("tally").map(Vec::as_slice).unwrap_or_default(),
        ["src/sum"]
    );
    assert!(!aliases.contains_key("default"));
    assert!(!aliases.contains_key("bumped"));
}

#[test]
fn setup_files_from_bindings_reads_multiline_arrays() {
    let source = "const files = [\n  './src/start.ts',\n  './src/other.ts',\n];\nexport default { test: { setupFiles: files } }\n";
    assert_eq!(
        setup_files_from_bindings(source),
        vec!["./src/start.ts".to_string(), "./src/other.ts".to_string()]
    );
}

#[test]
fn files_that_share_a_module_path_get_a_key_each() {
    let files = [
        "src/help.js",
        "src/help.ts",
        "src/one.ts",
        "src/two/index.ts",
    ]
    .map(PathBuf::from);
    let keys = module_keys_for_workspace_files(&files);
    let [js, ts, one, _] = files.each_ref().map(|file| keys[file].as_str());
    assert_ne!(js, ts);
    assert_eq!([module_path(js), module_path(ts)], ["src/help"; 2]);
    assert_eq!([bare_module(js), bare_module(ts)], ["src/help"; 2]);
    assert_eq!(one, "src/one");
    let mut texts = HashMap::new();
    for (key, file) in [
        ("src/__mocks__/help::src/__mocks__/help.js", "help.js"),
        ("src/__mocks__/help::src/__mocks__/help.ts", "help.ts"),
    ] {
        texts.insert(key.to_string(), (PathBuf::from(file), Cow::Borrowed("")));
    }
    assert_eq!(manual_mock_keys(&texts, js).len(), 2);
}

#[test]
fn setup_files_read_a_typed_binding_and_skip_lists_that_never_close() {
    let source = "const files: string[] = ['./src/start.ts']\nexport default { test: { setupFiles: files } }\n";
    assert_eq!(
        setup_files_from_bindings(source),
        vec!["./src/start.ts".to_string()]
    );
    let open = format!(
        "{}export default {{ test: {{ setupFiles: files }} }}\n",
        "const files = ['./src/start.ts'\n".repeat(3_000)
    );
    assert!(setup_files_from_bindings(&open).is_empty());
}
