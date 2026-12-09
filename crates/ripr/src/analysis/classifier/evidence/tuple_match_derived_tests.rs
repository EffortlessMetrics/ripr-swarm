#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classifier"))]
use super::*;

/// Parse `expression` as the initializer of a single `let` in a function.
fn expr(expression: &str) -> Option<ast::Expr> {
    let source = format!("fn probe() {{ let value = {expression}; }}");
    let root = parsed(&source)?;
    let function = named_function(&root, "probe")?;
    let statement = function.body()?.stmt_list()?.statements().next()?;
    match statement {
        ast::Stmt::LetStmt(binding) => binding.initializer(),
        _ => None,
    }
}

fn standalone(owner: &str, test: &str) -> bool {
    assertion_namespace_is_standalone(Path::new(owner), Path::new(test))
}

#[test]
fn identifiers_must_start_with_a_letter_or_underscore() {
    for accepted in ["receipt", "_receipt", "r2", "_"] {
        assert!(valid_identifier(accepted), "{accepted}");
    }
    for rejected in ["", "2r", "a-b", "a.b", "a b", "r#type", "é"] {
        assert!(!valid_identifier(rejected), "{rejected}");
    }
}

#[test]
fn closure_parameter_requires_one_plain_identifier() {
    let parameter = |source: &str| {
        expr(source)
            .and_then(|value| ast::ClosureExpr::cast(value.syntax().clone()))
            .and_then(|closure| closure_parameter(&closure))
    };
    assert_eq!(parameter("|receipt| 1"), Some("receipt".to_string()));
    assert_eq!(parameter("| receipt | 1"), Some("receipt".to_string()));
    for source in [
        "|&receipt| 1",
        "|(a, b)| 1",
        "|a, b| 1",
        "|| 1",
        "|receipt: &R| 1",
    ] {
        assert_eq!(parameter(source), None, "{source}");
    }
}

#[test]
fn task_identity_needs_exactly_one_positive_comparison_with_the_receipt_id() {
    let supported =
        |source: &str| expr(source).is_some_and(|value| supported_task_identity(&value, "receipt"));
    assert!(supported("receipt.id == task_id"));
    assert!(supported("task_id == receipt.id"));
    for source in [
        "receipt.id != task_id",
        "receipt.id == task_id && flag == other",
        "other.id == task_id",
        "receipt.id == task.id",
        "receipt.id",
    ] {
        assert!(expr(source).is_some(), "control must parse: {source}");
        assert!(!supported(source), "{source}");
    }
}

#[test]
fn request_membership_needs_a_positive_receipt_lookup_over_the_request_set() {
    let supported = |source: &str| {
        expr(source).is_some_and(|value| supported_request_membership(&value, "receipt"))
    };
    assert!(supported(
        "requests.iter().any(|id| records.get(&receipt.id).is_some_and(|set| set.contains(id)))"
    ));
    for source in [
        // Negated, inequality, or lookup keyed by some other binding.
        "!requests.iter().any(|id| records.get(&receipt.id).is_some_and(|set| set.contains(id)))",
        "requests.iter().any(|id| records.get(&receipt.id).is_some_and(|set| set.contains(id) && id != other))",
        "requests.iter().any(|id| records.get(&other.id).is_some_and(|set| set.contains(id)))",
        "records.get(&receipt.id).is_some_and(|set| set.contains(id))",
    ] {
        assert!(expr(source).is_some(), "control must parse: {source}");
        assert!(!supported(source), "{source}");
    }
}

#[test]
fn closure_tail_must_return_some_of_the_receipt_and_relation_pair() {
    let returns = |source: &str| {
        expr(source).is_some_and(|value| returns_relation(&value, "receipt", "relation"))
    };
    assert!(returns("Some((receipt, relation))"));
    for source in [
        "Some((relation, receipt))",
        "Some((receipt, other))",
        "Some((receipt, relation, extra))",
        "Some(receipt)",
        "Ok((receipt, relation))",
        "(receipt, relation)",
    ] {
        assert!(expr(source).is_some(), "control must parse: {source}");
        assert!(!returns(source), "{source}");
    }
}

#[test]
fn none_arm_must_return_the_bare_none_path() {
    let none_arm = |source: &str| expr(source).is_some_and(|value| returns_none(&value));
    assert!(none_arm("return None"));
    for source in ["None", "return Some(1)", "return", "return other::None"] {
        assert!(expr(source).is_some(), "control must parse: {source}");
        assert!(!none_arm(source), "{source}");
    }
}

#[test]
fn tuple_patterns_are_exactly_two_boolean_literals() {
    let pattern = |source: &str| {
        let text = format!("fn probe() {{ match (a, b) {{ {source} => 1, _ => 2 }} }}");
        let root = parsed(&text)?;
        let function = named_function(&root, "probe")?;
        let tail = function.body()?.stmt_list()?.tail_expr()?;
        let arm = ast::MatchExpr::cast(tail.syntax().clone())?
            .match_arm_list()?
            .arms()
            .next()?;
        bool_pattern(&arm.pat()?)
    };
    assert_eq!(pattern("(true, false)"), Some([true, false]));
    assert_eq!(pattern("(false, true)"), Some([false, true]));
    for source in [
        "(true, _)",
        "(true,)",
        "(true, false, true)",
        "true",
        "(1, 0)",
    ] {
        assert_eq!(pattern(source), None, "{source}");
    }
}

#[test]
fn plain_strings_exclude_escapes_quotes_and_raw_or_non_string_literals() {
    let plain = |source: &str| expr(source).and_then(|value| plain_string(&value));
    assert_eq!(
        plain(r#""request_identity_v2""#),
        Some("request_identity_v2".to_string())
    );
    assert_eq!(plain(r#""""#), Some(String::new()));
    for source in [r#""a\nb""#, r##"r#"raw"#"##, "1", "true", "name"] {
        assert!(expr(source).is_some(), "control must parse: {source}");
        assert_eq!(plain(source), None, "{source}");
    }
}

#[test]
fn derived_arm_text_matches_with_or_without_trailing_comma_or_by_pattern() {
    let selected = single_arm(r#"(true, false) => "join","#);
    assert!(selected.is_some());
    let matches = |claimed: &str| {
        selected
            .as_ref()
            .and_then(|value| arm_source_matches(value, claimed))
    };
    assert_eq!(matches(r#"(true, false) => "join""#), Some(true));
    assert_eq!(matches(r#"  (true, false) => "join" , "#), Some(true));
    // The pattern prefix alone is an accepted claim; a different arm is not.
    assert_eq!(matches("(true, false) =>"), Some(true));
    assert_eq!(matches(r#"(true, false) => "other""#), Some(false));
    assert_eq!(matches(r#"(false, true) => "join""#), Some(false));
    // `single_arm` rejects zero or several arms.
    assert!(single_arm("").is_none());
    assert!(single_arm(r#"(true, true) => "a", (true, false) => "b""#).is_none());
}

#[test]
fn test_namespace_rejects_glob_alias_and_foreign_items() {
    let plain = |source: &str| parsed(source).is_some_and(|root| test_namespace_is_plain(&root));
    assert!(plain("use crate::terminalize_proof; #[test] fn t() {}"));
    for source in [
        "use crate::*; fn t() {}",
        "use crate::terminalize_proof as other; fn t() {}",
        "use std::assert_eq; fn t() {}",
        "macro_rules! m { () => {}; } fn t() {}",
        "struct Receipt; fn t() {}",
        "const X: u8 = 1; fn t() {}",
    ] {
        assert!(parsed(source).is_some(), "control must parse: {source}");
        assert!(!plain(source), "{source}");
    }
}

#[test]
fn package_root_is_everything_before_the_last_src_component() {
    let root = |path: &str| conventional_package_root(Path::new(path));
    assert_eq!(
        root("crates/ripr/src/lib.rs"),
        Some(PathBuf::from("crates/ripr"))
    );
    assert_eq!(root("src/lib.rs"), Some(PathBuf::new()));
    // The last `src` wins, and a trailing `src` has no file under it.
    assert_eq!(root("a/src/b/src/x.rs"), Some(PathBuf::from("a/src/b")));
    assert_eq!(root("a/src"), None);
    assert_eq!(root("a/lib.rs"), None);
    assert_eq!(root("../a/src/lib.rs"), None);
    assert_eq!(root("/abs/src/lib.rs"), None);
}

#[test]
fn crate_root_files_are_lib_main_or_direct_bin_sources_only() {
    let root = |path: &str| conventional_source_crate_root(Path::new(path));
    for path in [
        "src/lib.rs",
        "src/main.rs",
        "src/bin/tool.rs",
        "crates/ripr/src/lib.rs",
        "crates/ripr/src/bin/tool.rs",
    ] {
        assert!(root(path), "{path}");
    }
    for path in [
        "src/other.rs",
        "src/bin/tool.txt",
        "src/bin/nested/tool.rs",
        "src/nested/lib.rs",
        "lib.rs",
        "crates/ripr/lib.rs",
    ] {
        assert!(!root(path), "{path}");
    }
}

#[test]
fn assertions_stay_in_the_owner_crate_root_or_its_flat_tests_directory() {
    // Same-file tests only count when the file is itself a crate root.
    assert!(standalone(
        "crates/ripr/src/lib.rs",
        "crates/ripr/src/lib.rs"
    ));
    assert!(!standalone(
        "crates/ripr/src/inner.rs",
        "crates/ripr/src/inner.rs"
    ));
    // Flat `tests/*.rs` of the same package are standalone.
    assert!(standalone(
        "crates/ripr/src/inner.rs",
        "crates/ripr/tests/derived.rs"
    ));
    assert!(standalone("src/inner.rs", "tests/derived.rs"));
    for test in [
        "crates/ripr/tests/nested/derived.rs",
        "crates/ripr/tests/derived.txt",
        "crates/ripr/tests",
        "crates/other/tests/derived.rs",
        "crates/ripr/src/derived.rs",
        "crates/ripr/benches/derived.rs",
    ] {
        assert!(!standalone("crates/ripr/src/inner.rs", test), "{test}");
    }
    // An owner outside any `src` directory has no package to anchor to.
    assert!(!standalone("scripts/inner.rs", "tests/derived.rs"));
}

const OWNER: &str = "fn join(receipts: &[Receipt], requests: &[String], task_id: &str) -> Vec<(Receipt, &'static str)> {
    receipts.iter().filter_map(|receipt| {
        let in_request = requests.iter().any(|id| records.get(&receipt.id).is_some_and(|set| set.contains(id)));
        let same_task = receipt.id == task_id;
        let relation = match (in_request, same_task) {
            (false, false) => return None,
            (true, true) => \"both\",
            (true, false) => \"request\",
            (false, true) => \"task\",
        };
        Some((receipt, relation))
    }).collect()
}
";

fn probe_at(line: usize, before: Option<&str>, after: &str) -> Probe {
    Probe {
        before_condition: None,
        id: crate::domain::ProbeId("probe:test".to_string()),
        location: crate::domain::SourceLocation::new("src/lib.rs", line, 1),
        owner: None,
        family: ProbeFamily::MatchArm,
        delta: crate::domain::DeltaKind::Value,
        before: before.map(str::to_string),
        after: Some(after.to_string()),
        expression: after.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

fn line_of(source: &str, needle: &str) -> Option<usize> {
    source
        .lines()
        .position(|line| line.contains(needle))
        .map(|index| index + 1)
}

fn witness(source: &str, needle: &str, before: Option<&str>) -> Option<DerivedWitness> {
    let root = parsed(source)?;
    let function = named_function(&root, "join")?;
    let line = line_of(source, needle)?;
    let after = needle.trim_end_matches(',');
    derived_witness(source, &function, &probe_at(line, before, after))
}

#[test]
fn the_changed_arm_of_the_derived_tuple_match_yields_its_input_and_unique_result()
-> Result<(), String> {
    let selected = witness(OWNER, "(true, false) => \"request\",", None)
        .ok_or("the fixture owner is the supported shape")?;
    assert_eq!(selected.input, [true, false]);
    assert_eq!(selected.result, "request");
    assert!(!selected.terminal);
    let other = witness(OWNER, "(false, true) => \"task\",", None).ok_or("task arm")?;
    assert_eq!(other.input, [false, true]);
    assert_eq!(other.result, "task");
    // The `(false, false)` arm is the `None` exit, never a changed witness.
    assert!(witness(OWNER, "(false, false) => return None,", None).is_none());
    Ok(())
}

#[test]
fn a_changed_line_that_is_not_an_arm_start_selects_nothing() -> Result<(), String> {
    let root = parsed(OWNER).ok_or("fixture parses")?;
    let function = named_function(&root, "join").ok_or("fixture owner")?;
    let line = line_of(OWNER, "(true, false) =>").ok_or("arm line")?;
    let probe =
        |line: usize, after: &str| derived_witness(OWNER, &function, &probe_at(line, None, after));
    assert!(probe(line, "(true, false) => \"request\",").is_some());
    // Wrong line for the claimed arm text, or arm text of another arm.
    assert!(probe(line + 1, "(true, false) => \"request\",").is_none());
    assert!(probe(line, "(true, false) => \"other\",").is_none());
    assert!(probe(1, "(true, false) => \"request\",").is_none());
    Ok(())
}

#[test]
fn the_old_arm_must_keep_the_pattern_and_change_the_result() {
    let needle = "(true, false) => \"request\",";
    let with_before = |before: &str| witness(OWNER, needle, Some(before));
    assert!(with_before("(true, false) => \"old\",").is_some());
    // Same result: nothing changed.
    assert!(with_before("(true, false) => \"request\",").is_none());
    // A different pattern is a different arm, not this edit.
    assert!(with_before("(false, true) => \"old\",").is_none());
    // An unreadable, guarded or multi-arm old text refuses.
    assert!(with_before("(true, false) if flag => \"old\",").is_none());
    assert!(with_before("(true, false) => compute(),").is_none());
    assert!(with_before("(true, false) => \"a\", (true, true) => \"b\",").is_none());
    assert!(with_before("not an arm").is_none());
}

fn mutated(from: &str, to: &str) -> String {
    assert!(OWNER.contains(from), "control must apply: {from}");
    OWNER.replacen(from, to, 1)
}

#[test]
fn an_owner_outside_the_exact_four_arm_shape_is_refused() {
    let needle = "(true, false) => \"request\",";
    assert!(witness(OWNER, needle, None).is_some(), "control");
    for (name, source) in [
        (
            "duplicate result literal",
            mutated("(true, true) => \"both\"", "(true, true) => \"request\""),
        ),
        (
            "guarded arm",
            mutated("(true, true) =>", "(true, true) if flag =>"),
        ),
        (
            "attribute on an arm",
            mutated("(true, true) =>", "#[allow(unused)] (true, true) =>"),
        ),
        (
            "missing arm",
            mutated("            (false, true) => \"task\",\n", ""),
        ),
        (
            "repeated pattern",
            mutated("(false, true) => \"task\"", "(true, true) => \"task\""),
        ),
        (
            "none arm returns a value",
            mutated("return None", "return Some(1)"),
        ),
        (
            "none arm is a bare expression",
            mutated("return None", "None"),
        ),
        (
            "wildcard pattern",
            mutated("(false, true) => \"task\"", "(false, _) => \"task\""),
        ),
        (
            "escaped result literal",
            mutated("\"task\"", "\"ta\\\\sk\""),
        ),
        (
            "same name in both tuple slots",
            mutated(
                "match (in_request, same_task)",
                "match (in_request, in_request)",
            ),
        ),
        (
            "closure returns the wrong pair",
            mutated("Some((receipt, relation))", "Some((relation, receipt))"),
        ),
        (
            "task identity uses an inequality",
            mutated("receipt.id == task_id", "receipt.id != task_id"),
        ),
        (
            "request membership is negated",
            mutated("= requests.iter()", "= !requests.iter()"),
        ),
        (
            "closure body has an extra statement",
            mutated(
                "        Some((receipt, relation))",
                "        let extra = 1;\n        Some((receipt, relation))",
            ),
        ),
        ("owner is async", mutated("fn join", "async fn join")),
        (
            "owner carries an attribute",
            mutated("fn join", "#[inline]\nfn join"),
        ),
        (
            "owner is not a filter_map collect",
            mutated(".collect()\n}", ".count()\n}"),
        ),
        (
            "owner has a leading statement",
            mutated("    receipts.iter()", "    let n = 1;\n    receipts.iter()"),
        ),
    ] {
        // The attribute and async mutations shift lines; relocate the arm.
        assert!(
            witness(&source, needle, None).is_none(),
            "{name} must be refused"
        );
    }
}

#[test]
fn each_derived_match_in_one_owner_selects_only_the_arm_on_the_changed_line() -> Result<(), String>
{
    let doubled = OWNER.replace(
        "    }).collect()\n}",
        "    }).chain(receipts.iter().filter_map(|receipt| {\n        let in_request = requests.iter().any(|id| records.get(&receipt.id).is_some_and(|set| set.contains(id)));\n        let same_task = receipt.id == task_id;\n        let relation = match (in_request, same_task) {\n            (false, false) => return None,\n            (true, true) => \"both2\",\n            (true, false) => \"request2\",\n            (false, true) => \"task2\",\n        };\n        Some((receipt, relation))\n    })).collect()\n}",
    );
    assert_ne!(doubled, OWNER, "control must apply");
    let root = parsed(&doubled).ok_or("doubled fixture parses")?;
    let function = named_function(&root, "join").ok_or("owner")?;
    let select = |needle: &str| {
        let line = line_of(&doubled, needle)?;
        derived_witness(&doubled, &function, &probe_at(line, None, needle))
            .map(|selected| (selected.input, selected.result))
    };
    assert_eq!(
        select("(true, false) => \"request\","),
        Some(([true, false], "request".to_string()))
    );
    assert_eq!(
        select("(true, false) => \"request2\","),
        Some(([true, false], "request2".to_string()))
    );
    // The first match's text on the second match's line selects nothing.
    let line = line_of(&doubled, "\"request2\"").ok_or("second match line")?;
    let wrong = probe_at(line, None, "(true, false) => \"request\",");
    assert!(derived_witness(&doubled, &function, &wrong).is_none());
    Ok(())
}

#[test]
fn a_function_name_must_be_defined_exactly_once() -> Result<(), String> {
    let once = parsed("fn a() {} fn b() {}").ok_or("parses")?;
    assert!(named_function(&once, "a").is_some());
    assert!(named_function(&once, "missing").is_none());
    let twice = parsed("fn a() {} fn a() {}").ok_or("parses")?;
    assert!(named_function(&twice, "a").is_none());
    // Only top-level functions count.
    let nested = parsed("mod m { fn a() {} }").ok_or("parses")?;
    assert!(named_function(&nested, "a").is_none());
    Ok(())
}
