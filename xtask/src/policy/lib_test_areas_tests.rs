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

#[test]
fn perl_step_areas_must_cover_every_perl_named_test() -> Result<(), String> {
    let mut files = sources(&[
        ("analysis/language/perl/facts.rs", "pub fn read() {}\n"),
        ("cli/commands.rs", "fn perl_command() {}\n"),
        ("analysis/language/perl.rs", "#[cfg(test)] mod tests;"),
        ("app.rs", "#[cfg(test)] mod tests;"),
        ("config.rs", "#[cfg(test)] mod tests;"),
        (
            "lib.rs",
            r#"#[cfg(test)] #[path = "domain/cases.rs"] mod perl_checks;"#,
        ),
        ("output/json.rs", "#[cfg(test)] mod tests;"),
        ("lsp.rs", "#[cfg(test)] mod tests;"),
    ]);
    let mut add = |path: &str, body: &str| {
        files.insert(path.to_string(), gated(&area_for(path), body));
    };
    // Rust uses declared names, including #[path] mounts and names after a
    // comment. A declaration quoted in a comment or string must not count.
    add(
        "analysis/language/perl/tests.rs",
        "#[test]\nfn reads() {}\n",
    );
    add(
        "output/json/tests.rs",
        "#[test]\nfn renders_perl_card() {}\n",
    );
    add(
        "app/tests.rs",
        "mod perl_cases {\n    #[test]\n    fn one() {}\n}\n",
    );
    add("domain/cases.rs", "#[test] fn handles_extension() {}");
    add("config/tests.rs", "#[test] fn /* why */ handles_perl() {}");
    add(
        "lsp/tests.rs",
        "// fn fake_perl()\n#[test]\nfn opens() { let _ = \"fn fake_perl()\"; }\n",
    );
    let areas = |value: &str| perl_step_areas(&format!("env:\n  RIPR_LIB_TEST_AREAS: {value}\n"));

    let findings = area_findings(&files, &shared(&[]))?;
    assert!(findings.violations.is_empty(), "{findings:?}");
    let complete = areas("analysis::language::perl,app,config,domain,output")?;
    assert_eq!(
        perl_step_violations(&findings.perl_areas, &complete)?,
        Vec::<String>::new()
    );

    for missing in &complete {
        let mut partial = complete.clone();
        partial.remove(missing);
        let violations = perl_step_violations(&findings.perl_areas, &partial)?;
        assert_eq!(violations.len(), 1, "{missing}: {violations:?}");
        assert!(
            violations[0].contains(&format!("add `{missing}` to the step's")),
            "{violations:?}"
        );
    }

    let mut wider = complete;
    wider.insert("lsp".to_string());
    let extra = perl_step_violations(&findings.perl_areas, &wider)?;
    assert_eq!(extra.len(), 1, "{extra:?}");
    assert!(extra[0].contains("lib-test area `lsp`"), "{extra:?}");
    Ok(())
}

#[test]
fn perl_step_requires_the_parent_gate_of_an_ungated_child() -> Result<(), String> {
    for (declaration, child) in [
        ("mod cases;", "app/tests/cases.rs"),
        (r#"#[path = "mounted.rs"] mod cases;"#, "app/mounted.rs"),
    ] {
        let mut files = sources(&[
            ("lib.rs", "mod app;"),
            ("app.rs", "#[cfg(test)] mod tests;"),
            (child, "#[test] fn handles_perl() {}"),
        ]);
        files.insert("app/tests.rs".to_string(), gated("app", declaration));

        let findings = area_findings(&files, &shared(&[]))?;
        assert!(findings.violations.is_empty(), "{findings:?}");
        let missing = perl_step_violations(&findings.perl_areas, &BTreeSet::new())?;
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert!(missing[0].contains(child), "{missing:?}");
        assert!(
            missing[0].contains("add `app` to the step's"),
            "{missing:?}"
        );
        let complete = BTreeSet::from(["app".to_string()]);
        assert!(perl_step_violations(&findings.perl_areas, &complete)?.is_empty());
    }
    Ok(())
}

#[test]
fn perl_step_areas_come_from_exactly_one_line() {
    let two = "RIPR_LIB_TEST_AREAS: a\nRIPR_LIB_TEST_AREAS: b\n";
    for (workflow, reason) in [
        ("run: cargo test\n", "on exactly one"),
        (two, "on exactly one"),
        ("RIPR_LIB_TEST_AREAS:\n", "names no area"),
    ] {
        let refused = perl_step_areas(workflow);
        assert!(
            matches!(&refused, Err(text) if text.contains(reason)),
            "{workflow:?}: {refused:?}"
        );
    }
    let empty = perl_step_violations(&BTreeMap::new(), &shared(&["app"]));
    assert!(
        matches!(&empty, Err(text) if text.contains("zero Perl-named tests")),
        "{empty:?}"
    );
}
