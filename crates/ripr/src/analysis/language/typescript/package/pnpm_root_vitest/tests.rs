use super::*;

#[test]
fn a_block_list_of_plain_patterns_is_read() {
    let text = "# the members\npackages:\n  - packages/*\n  - 'tooling/*' # shared\n\n  - \"!packages/old\"\ncatalog:\n  vite: ^8\n";
    assert_eq!(
        workspace_members(text),
        Some(vec![
            "packages/*".to_string(),
            "tooling/*".to_string(),
            "!packages/old".to_string()
        ])
    );
    // The items may stand at the key's own column.
    assert_eq!(
        workspace_members("packages:\n- a\n"),
        Some(vec!["a".to_string()])
    );
    for text in [
        "catalog:\n  vite: ^8\n",
        "packages: ['packages/*']\n",
        "packages:\ncatalog: {}\n",
        "packages:\n  - 'packages/{a,b}'\n",
        "packages:\n  - ../other\n",
        "packages:\n  names: a\n",
    ] {
        assert_eq!(workspace_members(text), None, "{text}");
    }
}

#[test]
fn only_a_whole_plain_vitest_script_starts_the_run() {
    for script in ["vitest", "vitest run", "pnpm vitest --coverage"] {
        assert!(script_is_plain_vitest(script), "{script}");
    }
    for script in [
        "",
        "vitest run packages/a",
        "vitest --config unit.ts",
        "pnpm build && vitest",
        "turbo test",
        "jest",
    ] {
        assert!(!script_is_plain_vitest(script), "{script}");
    }
}

#[test]
fn a_script_with_another_config_or_root_is_seen() {
    for script in [
        "vitest --config vitest.e2e.ts",
        "pnpm build && vitest run -c e2e.ts",
        "vitest --root packages/a",
        "vitest --dir=packages/a",
    ] {
        assert!(
            selects_another_config(&serde_json::json!(script)),
            "{script}"
        );
    }
    for script in [
        "vitest --project unit",
        "vitest --tags-filter=!slow",
        "prettier -c .",
        "rollup --config rollup.config.js",
    ] {
        assert!(
            !selects_another_config(&serde_json::json!(script)),
            "{script}"
        );
    }
}
