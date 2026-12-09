#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::RaRustSyntaxAdapter;
use super::RustSyntaxAdapter;

#[test]
fn parser_path_credits_err_guard_in_test_facts() -> Result<(), String> {
    let source = "use parity_err_guard::discounted_total;\n\n#[test]\nfn boundary_matches_expected() -> Result<(), String> {\n    let actual = discounted_total(100, 100);\n    let expected = 90;\n    if actual != expected {\n        return Err(format!(\"actual={actual:?}\"));\n    }\n    Ok(())\n}\n";
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("tests/pricing.rs"), source)
        .map_err(|error| error.to_string())?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "boundary_matches_expected")
        .ok_or_else(|| format!("test missing: {:?}", facts.tests))?;
    assert!(
        test.assertions
            .iter()
            .any(|oracle| oracle.kind == crate::domain::OracleKind::RelationalCheck),
        "guard must credit through the parser path: {:?}",
        test.assertions
    );
    Ok(())
}

#[test]
fn parser_path_credits_guarded_routing_match_in_test_facts() -> Result<(), String> {
    // #3709: the guarded-routing form over a direct callee result —
    // guarded accept arm plus loud catch-all, no `Ok` arm, as in the
    // historical `expect_response` harness — must credit through the
    // parser path, and the line-scanned joiner must not also swallow
    // the same statement into a duplicate/mock-expectation fact.
    let source = concat!(
        "use routes_fixture::expect_ready;\n",
        "\n",
        "#[test]\n",
        "fn rejects_unready_kind() {\n",
        "    match expect_ready(\"busy\", 12) {\n",
        "        Err(error) if error.kind() == io::ErrorKind::InvalidData => {}\n",
        "        result => bail!(\"accepted: {result:?}\"),\n",
        "    }\n",
        "}\n",
    );
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("tests/routes.rs"), source)
        .map_err(|error| error.to_string())?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "rejects_unready_kind")
        .ok_or_else(|| format!("test missing: {:?}", facts.tests))?;
    let guarded: Vec<_> = test
        .assertions
        .iter()
        .filter(|oracle| oracle.kind == crate::domain::OracleKind::GuardedResultMatch)
        .collect();
    assert_eq!(
        guarded.len(),
        1,
        "exactly one guarded Result match oracle: {:?}",
        test.assertions
    );
    assert!(
        guarded[0].text.contains("match expect_ready(..)"),
        "the scrutinee callee is the binding token: {}",
        guarded[0].text
    );
    assert!(
        !test
            .assertions
            .iter()
            .any(|oracle| oracle.kind == crate::domain::OracleKind::MockExpectation),
        "the expect_-sniff joiner must not swallow the owned match: {:?}",
        test.assertions
    );
    Ok(())
}

/// #3727 Slice A: on the parser path the guarded-match shadow defeat
/// derives from the parser-produced body facts. The `let` shadow sits
/// BEFORE the match, so the positional rule defeats under either
/// coordinate base; the base itself is pinned by
/// `parser_path_shadow_facts_share_the_scan_text_coordinate_base`,
/// which puts the binding after a compact match under the same
/// attribute lines. The clean control above proves the same shape
/// credits when no shadow exists.
#[test]
fn parser_path_shadow_defeats_guarded_match_through_facts() -> Result<(), String> {
    let source = concat!(
        "use routes_fixture::expect_ready;\n",
        "\n",
        "#[test]\n",
        "fn rejects_unready_kind() {\n",
        "    let expect_ready = build();\n",
        "    match expect_ready(\"busy\", 12) {\n",
        "        Err(error) if error.kind() == io::ErrorKind::InvalidData => {}\n",
        "        result => bail!(\"accepted: {result:?}\"),\n",
        "    }\n",
        "}\n",
    );
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("tests/routes.rs"), source)
        .map_err(|error| error.to_string())?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "rejects_unready_kind")
        .ok_or_else(|| format!("test missing: {:?}", facts.tests))?;
    assert!(
        test.let_bindings
            .iter()
            .any(|binding| binding.name == "expect_ready" && binding.line == 1),
        "the shadow binding fact is body-relative line 1: {:?}",
        test.let_bindings
    );
    assert!(
        !test
            .assertions
            .iter()
            .any(|oracle| oracle.kind == crate::domain::OracleKind::GuardedResultMatch),
        "a fact-shadowed bare scrutinee must not credit through the parser path: {:?}",
        test.assertions
    );
    Ok(())
}

/// #3739 review (coderabbit h6cfG): the guarded scan's use-site
/// coordinate counts 0-based lines from the TOP of `function_text`
/// (attributes included), so the parser facts fed to the shadow
/// authority must share that base. The pre-fix fn-keyword base made a
/// `let` AFTER a guarded match defeat that earlier oracle whenever
/// attribute lines sat above the `fn` — one attribute line suffices
/// when the match is compact enough for the binding to follow within
/// the attribute count. The positional rule must keep crediting the
/// match here; the sibling test above pins the let-BEFORE defeat.
#[test]
fn parser_path_shadow_facts_share_the_scan_text_coordinate_base() -> Result<(), String> {
    let source = concat!(
        "use routes_fixture::expect_ready;\n",
        "\n",
        "#[test]\n",
        "fn rejects_unready_kind() {\n",
        "    match expect_ready(\"busy\", 12) { Err(error) if error.kind() == io::ErrorKind::InvalidData => {} result => bail!(\"accepted: {result:?}\") }\n",
        "    let expect_ready = build();\n",
        "}\n",
    );
    let facts = RaRustSyntaxAdapter
        .summarize_file(std::path::Path::new("tests/routes.rs"), source)
        .map_err(|error| error.to_string())?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "rejects_unready_kind")
        .ok_or_else(|| format!("test missing: {:?}", facts.tests))?;
    assert!(
        test.let_bindings
            .iter()
            .any(|binding| binding.name == "expect_ready" && binding.line == 2),
        "the summarizer's binding fact is fn-relative line 2: {:?}",
        test.let_bindings
    );
    let guarded: Vec<_> = test
        .assertions
        .iter()
        .filter(|oracle| oracle.kind == crate::domain::OracleKind::GuardedResultMatch)
        .collect();
    assert_eq!(
        guarded.len(),
        1,
        "a binding AFTER the match must never suppress the earlier oracle \
             (shadow coordinates share the scan text's base): {:?}",
        test.assertions
    );
    Ok(())
}
