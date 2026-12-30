//! #23012: an unresolved package import is reported for the test that imports
//! the changed file's own entry point, not for a sibling's.

use super::*;

/// The specifier the finding on `Table` in `src/ui-solid-dom/Table.tsx` names.
fn named(specifiers: &[&str]) -> Option<String> {
    let owner = test_owner("Table", "src/ui-solid-dom/Table.tsx");
    let tests: Vec<TypeScriptTest> = specifiers
        .iter()
        .enumerate()
        .map(|(at, specifier)| TypeScriptTest {
            name: format!("test {at}"),
            file: format!("test/t{at}.test.tsx").into(),
            line: 3,
            body_text: "render(Table)".into(),
            imports_in_file: vec![TypeScriptImport {
                source: specifier.to_string(),
                imported: Some("Table".into()),
                local: "Table".into(),
                namespace: false,
            }]
            .into(),
            ..fixture_with_assertions(Vec::new())
        })
        .collect();
    super::super::static_limit::alias_gap_for_unresolved_import(
        &owner,
        &tests,
        |_| false,
        None,
        None,
        None,
    )
    .map(|gap| gap.specifier)
}

#[test]
fn the_changed_files_own_entry_point_comes_first() {
    for own in ["lib/ui-solid-dom", "@lib/ui-solid-dom", "lib/solid/Table"] {
        for specifiers in [["lib/ui-react-dom", own], [own, "lib/ui-react-dom"]] {
            assert_eq!(named(&specifiers).as_deref(), Some(own), "{specifiers:?}");
        }
    }
}

#[test]
fn without_one_the_first_test_is_named() {
    for specifiers in [
        ["lib/ui-react-dom", "lib/ui-svelte-dom"],
        ["lib", "lib/ui-solid"],
    ] {
        assert_eq!(
            named(&specifiers).as_deref(),
            Some(specifiers[0]),
            "{specifiers:?}"
        );
    }
}
