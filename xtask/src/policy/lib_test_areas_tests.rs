use super::*;

fn sources(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(path, text)| ((*path).to_string(), (*text).to_string()))
        .collect()
}

fn shared(entries: &[&str]) -> BTreeSet<String> {
    entries.iter().map(|entry| (*entry).to_string()).collect()
}

fn gated(area: &str, body: &str) -> String {
    format!("{}\n{body}", gate_line(area))
}

#[test]
fn area_follows_the_path_depth_rule() {
    assert_eq!(area_for("lsp/tests.rs"), "lsp");
    assert_eq!(area_for("output/human/tests.rs"), "output");
    assert_eq!(area_for("cli/commands/check_tests.rs"), "cli");
    assert_eq!(area_for("analysis/diff/tests.rs"), "analysis::diff");
    assert_eq!(
        area_for("analysis/seam_inventory/tests.rs"),
        "analysis::seam_inventory"
    );
    assert_eq!(
        area_for("analysis/language/python/tests.rs"),
        "analysis::language::python"
    );
    assert_eq!(
        area_for("analysis/classify/owner_pin/tests/mod.rs"),
        "analysis::classify::owner_pin"
    );
    assert_eq!(area_for("git_helper_pin_tests.rs"), "git_helper_pin_tests");
    assert_eq!(area_for("tests.rs"), "tests");
}

#[test]
fn gate_line_round_trips_and_rejects_other_lines() {
    let line = gate_line("analysis::diff");
    assert_eq!(
        line,
        "#![cfg(not(ripr_lib_test_skip = \"analysis::diff\"))]"
    );
    assert_eq!(gate_area(&line), Some("analysis::diff"));
    assert_eq!(gate_area("#![cfg(test)]"), None);
    assert_eq!(gate_area("use super::*;"), None);
}

#[test]
fn declarations_resolve_default_and_path_spellings() -> Result<(), String> {
    let source = "#[cfg(test)]\nmod tests;\n#[cfg(test)]\n#[path = \"check_tests.rs\"]\nmod check_tests;\nmod production;\n#[cfg(all(test, unix))]\nmod unix_only;\n#[cfg(test)]\nmod inline {\n}\n";
    let declared = declared_test_module_files("cli/commands.rs", &parse(source)?);
    assert_eq!(
        declared,
        vec![
            vec![
                "cli/commands/tests.rs".to_string(),
                "cli/commands/tests/mod.rs".to_string()
            ],
            vec!["cli/check_tests.rs".to_string()],
        ]
    );
    let from_mod = declared_test_module_files("lsp/mod.rs", &parse("#[cfg(test)]\nmod tests;\n")?);
    assert_eq!(
        from_mod,
        vec![vec![
            "lsp/tests.rs".to_string(),
            "lsp/tests/mod.rs".to_string()
        ]]
    );
    let parent = declared_test_module_files(
        "a/b.rs",
        &parse("#[cfg(test)]\n#[path = \"../shared_tests.rs\"]\nmod shared;\n")?,
    );
    assert_eq!(parent, vec![vec!["shared_tests.rs".to_string()]]);
    Ok(())
}

#[test]
fn a_correctly_gated_tree_passes() -> Result<(), String> {
    let tree = sources(&[
        (
            "lsp.rs",
            "#[cfg(test)]\nmod tests;\n#[cfg(test)]\nmod helpers;\n",
        ),
        ("lsp/tests.rs", &gated("lsp", "#[test]\nfn t() {}\n")),
        ("lsp/helpers.rs", "pub(crate) fn helper() {}\n"),
    ]);
    let findings = area_findings(&tree, &shared(&["lsp/helpers.rs"]))?;
    assert!(findings.violations.is_empty(), "{findings:?}");
    assert!(findings.notes.is_empty(), "{findings:?}");
    Ok(())
}

#[test]
fn a_missing_gate_is_a_note_with_the_line_to_add() -> Result<(), String> {
    let tree = sources(&[
        ("output.rs", "#[cfg(test)]\nmod tests;\n"),
        ("output/tests.rs", "#[test]\nfn t() {}\n"),
    ]);
    let findings = area_findings(&tree, &shared(&[]))?;
    assert!(findings.violations.is_empty(), "{findings:?}");
    assert_eq!(findings.notes.len(), 1, "{findings:?}");
    assert!(findings.notes[0].contains("has no lib-test area gate"));
    assert!(findings.notes[0].contains(&gate_line("output")));
    Ok(())
}

#[test]
fn a_wrong_area_is_refused() -> Result<(), String> {
    let tree = sources(&[
        ("output.rs", "#[cfg(test)]\nmod tests;\n"),
        ("output/tests.rs", &gated("lsp", "")),
    ]);
    let violations = area_findings(&tree, &shared(&[]))?.violations;
    assert_eq!(violations.len(), 1, "{violations:?}");
    assert!(violations[0].contains("gated to lib-test area `lsp`"));
    Ok(())
}

#[test]
fn a_gate_on_production_code_is_refused() -> Result<(), String> {
    let tree = sources(&[
        ("output.rs", "#[cfg(test)]\nmod tests;\nmod render;\n"),
        ("output/tests.rs", &gated("output", "")),
        ("output/render.rs", &gated("output", "pub fn render() {}\n")),
    ]);
    let violations = area_findings(&tree, &shared(&[]))?.violations;
    assert_eq!(violations.len(), 1, "{violations:?}");
    assert!(violations[0].starts_with("crates/ripr/src/output/render.rs carries"));
    Ok(())
}

#[test]
fn shared_entries_must_be_ungated_test_modules() -> Result<(), String> {
    let tree = sources(&[
        ("lsp.rs", "#[cfg(test)]\nmod tests;\n"),
        ("lsp/tests.rs", &gated("lsp", "")),
    ]);
    let violations = area_findings(&tree, &shared(&["lsp/tests.rs", "gone/tests.rs"]))?.violations;
    assert_eq!(violations.len(), 2, "{violations:?}");
    assert!(violations[0].contains("listed in policy/lib-test-area-shared.txt but carries"));
    assert!(violations[1].contains("lists gone/tests.rs"));
    Ok(())
}

#[test]
fn zero_test_modules_is_not_a_pass() -> Result<(), String> {
    let tree = sources(&[("lib.rs", "pub fn f() {}\n")]);
    let Err(error) = area_findings(&tree, &shared(&[])) else {
        return Err("zero test modules must not pass".to_string());
    };
    assert!(error.contains("zero subjects is not a pass"), "{error}");
    Ok(())
}
