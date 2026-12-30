#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

#[test]
fn test_body_probe_shapes_are_not_stored_but_production_and_nested_shapes_are() -> Result<(), String>
{
    let source = "\
pub fn price(amount: i32) -> i32 {
    if amount > 10 { return amount - 1; }
    amount
}

#[test]
fn prices_discount() {
    if price(11) > 9 { panic!(\"x\"); }
    fn helper(v: i32) -> bool {
        v > 3
    }
    assert!(helper(price(4)));
}

#[tokio::test]
async fn async_price() {
    if price(12) > 9 { panic!(\"y\"); }
}

#[test]
fn early_error() -> Result<(), String> {
    if price(1) > 0 { return Err(String::new()); }
    Ok(())
}
";
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), source)?;
    let lines: Vec<usize> = facts
        .probe_shapes
        .iter()
        .map(ProbeShapeFact::start_line)
        .collect();
    // Production body shapes stay.
    assert!(
        lines.contains(&2),
        "production predicate missing: {lines:?}"
    );
    // The nested production-role helper inside the test keeps its shape.
    assert!(
        lines.contains(&10),
        "nested helper shape missing: {lines:?}"
    );
    // Shapes on the test's own body lines (predicate, call deletion,
    // assertion) are dropped.
    assert!(
        !lines.iter().any(|line| matches!(line, 8 | 12)),
        "test-body shapes were stored: {lines:?}"
    );
    // Only a bare `#[test]` qualifies: the tokio test's body keeps its
    // predicate, because normalization re-reads harness attributes.
    assert!(lines.contains(&17), "tokio test shape missing: {lines:?}");
    // Error-path shapes stay even inside a plain test (twin pairing reads
    // them file-wide); the plain test's predicate on that line is gone.
    let line_22: Vec<&str> = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.start_line() == 22)
        .map(|shape| shape.kind.as_str())
        .collect();
    assert!(
        line_22.contains(&"error_path"),
        "error path dropped: {line_22:?}"
    );
    assert!(
        !line_22.contains(&"predicate"),
        "test predicate kept: {line_22:?}"
    );
    // The test functions are still indexed as tests.
    assert_eq!(facts.tests.len(), 3);
    Ok(())
}
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

/// #14882 review: the expect-test comparison's snapshot ceiling must not
/// restore credit to a compared value that is still an unfilled
/// `todo!()`. The control, a computed value, keeps the medium snapshot,
/// which also shows the parser recognized the comparison.
#[test]
fn an_expect_test_comparison_of_a_placeholder_lowers() -> Result<(), String> {
    let readings = |initializer: &str| -> Result<Vec<_>, String> {
        let source = format!(
            "#[test]\nfn t() {{\n    let expected: String = {initializer};\n    \
                 expect_test::expect![[\"value\"]].assert_eq(&expected);\n}}\n"
        );
        let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), &source)?;
        Ok(facts
            .tests
            .iter()
            .flat_map(|test| test.assertions.iter())
            .filter(|fact| fact.text.contains("assert_eq"))
            .map(|fact| (fact.kind.clone(), fact.strength.clone()))
            .collect())
    };
    let control = readings("render()")?;
    if !control.contains(&(
        crate::domain::OracleKind::Snapshot,
        crate::domain::OracleStrength::Medium,
    )) {
        return Err(format!(
            "premise: a computed value reads snapshot: {control:?}"
        ));
    }
    let lowered = readings("todo!(\"x\")")?;
    if lowered.is_empty()
        || lowered
            .iter()
            .any(|(_, strength)| *strength != crate::domain::OracleStrength::Unknown)
    {
        return Err(format!(
            "a placeholder compared value must lower: {lowered:?}"
        ));
    }
    Ok(())
}

/// #14810 round 3: the line-scanned path must lower an assertion that
/// names an unfilled placeholder local, exactly as the parser path does.
/// Without the filter an `ensure!`-style helper keeps strong credit while
/// the same assertion through the parser reads unknown.
#[test]
fn a_line_scanned_assertion_naming_a_placeholder_lowers() -> Result<(), String> {
    let source = concat!(
        "#[test]\n",
        "fn t() {\n",
        "    let expected: i32 = todo!(\"x\");\n",
        "    ensure!(price(10) == expected, \"price\");\n",
        "}\n",
    );
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), source)?;
    let fact = facts
        .tests
        .iter()
        .flat_map(|test| test.assertions.iter())
        .find(|fact| fact.text.contains("ensure!"))
        .ok_or_else(|| "expected a line-scanned ensure oracle".to_string())?;
    if fact.strength != crate::domain::OracleStrength::Unknown {
        return Err(format!(
            "a line-scanned assertion naming a placeholder must lower: {fact:?}"
        ));
    }
    Ok(())
}

#[test]
fn lexical_placeholder_reads_follow_the_assertion_scope() -> Result<(), String> {
    use crate::domain::OracleStrength::{Strong, Unknown};
    for assertion in [
        "assert_eq!(price(10), expected);",
        "ensure!(price(10) == expected);",
    ] {
        let unrelated = format!(
            "#[test]\nfn t() {{\nlet expected: i32 = todo!();\nlet other = |expected: i32| expected + 1;\n{assertion}\n}}"
        );
        let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), &unrelated)?;
        let fact = facts
            .tests
            .iter()
            .flat_map(|t| &t.assertions)
            .find(|fact| fact.text.trim_end_matches(';') == assertion.trim_end_matches(';'))
            .ok_or_else(|| format!("missing assertion: {unrelated}"))?;
        assert_eq!(fact.strength, Unknown, "{unrelated}");
        for (opening, closing) in [
            (
                "let other = |unused: i32,\nexpected: i32| {",
                "}; other(0, 7);",
            ),
            ("match (1, 2) { (expected, _) => {", "} }"),
            ("match (1, 2) { (_, expected) => {", "} }"),
            ("{ let Pair { expected, other } = pair();", "}"),
        ] {
            let source = format!(
                "#[test]\nfn t() {{\nlet expected: i32 = todo!();\n{opening}\n{assertion}\n{closing}\n{assertion}\n}}"
            );
            let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), &source)?;
            let readings: Vec<_> = facts
                .tests
                .iter()
                .flat_map(|t| &t.assertions)
                .filter(|f| f.text.trim_end_matches(';') == assertion.trim_end_matches(';'))
                .map(|f| f.strength.clone())
                .collect();
            assert_eq!(readings, [Strong, Unknown], "{source}");
        }
    }
    Ok(())
}

#[test]
fn placeholder_operands_and_inline_helpers_resolve_at_the_read() -> Result<(), String> {
    use crate::domain::OracleStrength::{Strong, Unknown};
    for (declaration, observer, expected) in [
        (
            "",
            "assert_eq!(price(10), { let expected: i32 = todo!(); expected });",
            Unknown,
        ),
        (
            "let expected: i32 = todo!();",
            "assert_eq!(price(10), { let expected = 7; expected });",
            Strong,
        ),
        (
            "",
            "ensure!(price(10) == { let expected: i32 = todo!(); expected });",
            Unknown,
        ),
        (
            "let expected: i32 = todo!();",
            "let check = |expected: i32| checks::assert_eq(price(10), expected);",
            Strong,
        ),
    ] {
        let call = if observer.starts_with("let check") {
            "check(7);"
        } else {
            ""
        };
        let source = format!("#[test]\nfn t() {{\n{declaration}\n{observer}\n{call}\n}}");
        let ast = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), &source)?;
        let parser = ast.tests.iter().flat_map(|t| &t.assertions);
        let scanned = crate::analysis::extract::extract_assertions(&source, 1);
        for facts in [parser.collect::<Vec<_>>(), scanned.iter().collect()] {
            let fact = facts
                .iter()
                .find(|f| f.text.contains("price(10)"))
                .ok_or_else(|| format!("missing oracle in {source}"))?;
            assert_eq!(fact.strength, expected, "{source}: {fact:?}");
        }
    }
    Ok(())
}

/// The control: the same line-scanned shape with a real expected value
/// keeps its strong credit.
#[test]
fn a_line_scanned_assertion_with_a_real_expected_value_keeps_strong() -> Result<(), String> {
    let source = concat!(
        "#[test]\n",
        "fn t() {\n",
        "    let expected: i32 = 7;\n",
        "    ensure!(price(10) == expected, \"price\");\n",
        "}\n",
    );
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), source)?;
    let fact = facts
        .tests
        .iter()
        .flat_map(|test| test.assertions.iter())
        .find(|fact| fact.text.contains("ensure!"))
        .ok_or_else(|| "expected a line-scanned ensure oracle".to_string())?;
    if fact.strength != crate::domain::OracleStrength::Strong {
        return Err(format!(
            "a real expected value must keep strong credit: {fact:?}"
        ));
    }
    Ok(())
}

/// #10363: the declaration table is built once per file, not once per
/// function or assertion, so a large test file stays linear.
#[test]
fn declaration_table_is_built_once_per_file_by_the_parser_adapter() -> Result<(), String> {
    let mut source = String::from("enum Only { Value }\n");
    for index in 0..40 {
        let test = "#[test]\nfn tN() {\n    assert_eq!(N, N);\n    assert!(matches!(make(), Only::Value));\n}\n";
        source.push_str(&test.replace('N', &index.to_string()));
    }
    let before = crate::analysis::extract::table_builds();
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), &source)?;
    let builds = crate::analysis::extract::table_builds() - before;
    if builds != 1 {
        return Err(format!("40 tests built {builds} declaration tables"));
    }
    // The table must be the file's own: `Only` is a single-variant enum there,
    // so the matches! assertion reads as a weak relational check.
    let weak = facts.tests.iter().all(|test| {
        test.assertions
            .iter()
            .any(|fact| fact.kind == crate::domain::OracleKind::RelationalCheck)
    });
    if !weak {
        return Err("an assertion was not read against the file's own enum".to_string());
    }
    // A file with no assertion never needs a table.
    let before = crate::analysis::extract::table_builds();
    RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), "pub fn f() -> i32 { 1 }\n")?;
    if crate::analysis::extract::table_builds() != before {
        return Err("a file without assertions built a declaration table".to_string());
    }
    Ok(())
}

/// #4558: where each `fn` sits, as a type-path call `T::name(` sees it.
#[test]
fn impl_context_names_the_self_type_only_for_plain_named_impls() -> Result<(), Box<dyn Error>> {
    let source = concat!(
        "pub fn current() {}\n",
        "pub struct LevelFilter;\n",
        "impl LevelFilter { pub fn inherent() { fn local() {} } }\n",
        "impl core::fmt::Display for crate::metadata::LevelFilter { fn fmt_like() {} }\n",
        "impl<T> Wrapper<T> { fn generic_args() {} }\n",
        "impl<T: Tr> Tr2 for T { fn blanket() {} }\n",
        "impl Tr for &LevelFilter { fn by_ref() {} }\n",
        "trait Tr { fn defaulted() {} }\n",
        "mod nested { pub fn in_module() {} }\n",
        "impl LevelFilter { const C: () = { fn in_const() {} }; }\n",
    );
    let facts = summarize_file_with_parser(Path::new("src/lib.rs"), source)?;
    let context = |name: &str| {
        facts
            .functions
            .iter()
            .find(|function| function.name == name)
            .map(|function| function.impl_context.clone())
    };
    let named = |self_type: &str| {
        Some(FunctionImplContext::Impl {
            self_type: self_type.to_string(),
        })
    };
    assert_eq!(context("current"), Some(FunctionImplContext::Free));
    assert_eq!(context("in_module"), Some(FunctionImplContext::Free));
    assert_eq!(context("local"), Some(FunctionImplContext::Free));
    assert_eq!(context("in_const"), Some(FunctionImplContext::Free));
    assert_eq!(context("inherent"), named("LevelFilter"));
    assert_eq!(context("fmt_like"), named("LevelFilter"));
    assert_eq!(context("generic_args"), named("Wrapper"));
    assert_eq!(context("blanket"), Some(FunctionImplContext::Unknown));
    assert_eq!(context("by_ref"), Some(FunctionImplContext::Unknown));
    assert_eq!(context("defaulted"), Some(FunctionImplContext::Unknown));
    Ok(())
}

#[test]
fn impl_block_attrs_are_kept_apart_from_the_method_attrs() -> Result<(), String> {
    let source = r#"
#[pymethods]
impl Ledger {
    #[getter]
    pub fn charge(&self) -> u64 { 1 }
}

#[pyfunction]
pub fn fee() -> u64 { 5 }
"#;
    let facts = summarize_file_with_parser(Path::new("src/lib.rs"), source)?;
    let function = |name: &str| {
        facts
            .functions
            .iter()
            .find(|function| function.name == name)
    };
    let charge = function("charge").ok_or("charge not summarized")?;
    assert_eq!(charge.attrs.to_vec(), vec!["#[getter]".to_string()]);
    assert_eq!(charge.impl_attrs, vec!["#[pymethods]".to_string()]);
    let fee = function("fee").ok_or("fee not summarized")?;
    assert_eq!(fee.attrs.to_vec(), vec!["#[pyfunction]".to_string()]);
    assert!(
        fee.impl_attrs.is_empty(),
        "a free function has no impl attributes"
    );
    Ok(())
}

#[test]
#[cfg(unix)]
fn parser_symbol_id_keeps_raw_byte_files_distinct() -> Result<(), Box<dyn Error>> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let source = "fn bounds_check() {}\n";
    let parse_a = SourceFile::parse(source, Edition::CURRENT);
    let parse_b = SourceFile::parse(source, Edition::CURRENT);
    let function = |tree: &SourceFile| {
        tree.syntax()
            .descendants()
            .find_map(ast::Fn::cast)
            .ok_or("function present")
    };
    let function_a = function(&parse_a.tree())?;
    let function_b = function(&parse_b.tree())?;
    let raw_a = Path::new(OsStr::from_bytes(b"pricing_\xff.rs"));
    let raw_b = Path::new(OsStr::from_bytes(b"pricing_\xfe.rs"));
    let id_a = parser_symbol_id(raw_a, &function_a, "bounds_check");
    let id_b = parser_symbol_id(raw_b, &function_b, "bounds_check");
    assert_ne!(
        id_a, id_b,
        "distinct raw-byte files must own distinct symbols"
    );
    Ok(())
}

fn temp_dir(name: &str) -> Result<PathBuf, Box<dyn Error>> {
    let stamp = crate::testing::unique_temp_suffix();
    let dir = std::env::temp_dir().join(format!("ripr-{name}-{stamp}"));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn write_manifest(root: &Path) -> Result<(), Box<dyn Error>> {
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='test'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    Ok(())
}

#[test]
fn ra_adapter_parses_valid_rust_source() -> Result<(), Box<dyn Error>> {
    let root = temp_dir("ra_parser")?;
    fs::create_dir_all(root.join("src"))?;
    write_manifest(&root)?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
pub fn calculate(x: i32, y: i32) -> i32 {
    if x > y { x } else { y }
}

#[test]
fn test_calculate() {
    assert_eq!(calculate(5, 3), 5);
}
"#,
    )?;

    let adapter = RaRustSyntaxAdapter;
    let text = fs::read_to_string(root.join("src/lib.rs"))?;
    let facts = adapter.summarize_file(&root.join("src/lib.rs"), &text)?;

    assert!(!facts.functions.is_empty());
    assert!(!facts.tests.is_empty());
    assert!(!facts.probe_shapes.is_empty());
    Ok(())
}

#[test]
fn ra_adapter_ignores_unannotated_helpers_in_test_files_and_keeps_rstest()
-> Result<(), Box<dyn Error>> {
    let root = temp_dir("ra_test_helpers")?;
    fs::create_dir_all(root.join("tests"))?;
    write_manifest(&root)?;
    fs::write(
        root.join("tests/pipeline.rs"),
        r#"
fn helper() {
    run_pipeline();
}

#[rstest]
#[case("alpha")]
fn parameterized_case(input: &str) {
    helper();
    assert_eq!(input, "alpha");
}

#[test]
fn integration_smoke() {
    helper();
}
"#,
    )?;

    let adapter = RaRustSyntaxAdapter;
    let text = fs::read_to_string(root.join("tests/pipeline.rs"))?;
    let facts = adapter.summarize_file(&root.join("tests/pipeline.rs"), &text)?;
    let test_names = facts
        .tests
        .iter()
        .map(|test| test.name.as_str())
        .collect::<Vec<_>>();

    assert_eq!(facts.functions.len(), 3);
    assert_eq!(test_names, vec!["parameterized_case", "integration_smoke"]);
    assert!(
        facts
            .tests
            .iter()
            .find(|test| test.name == "parameterized_case")
            .is_some_and(|test| test.attrs.iter().any(|attr| attr.contains("rstest"))),
        "rstest attrs should remain available for value resolution"
    );
    Ok(())
}

#[test]
fn ra_adapter_marks_inline_cfg_test_helpers_as_test_role() -> Result<(), Box<dyn Error>> {
    let root = temp_dir("ra_cfg_test_helpers")?;
    fs::create_dir_all(root.join("src"))?;
    write_manifest(&root)?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
pub fn production_control(value: i32) -> Result<i32, String> {
    if value < 0 { return Err("negative".to_string()); }
    Ok(value)
}

#[cfg(test)]
mod tests {
    fn helper_returns_result(value: i32) -> Result<(), String> {
        if value < 0 { return Err("negative".to_string()); }
        Ok(())
    }

    #[test]
    fn helper_is_evidence() {
        helper_returns_result(1).expect("fixture should pass");
    }
}
"#,
    )?;

    let adapter = RaRustSyntaxAdapter;
    let text = fs::read_to_string(root.join("src/lib.rs"))?;
    let facts = adapter.summarize_file(&root.join("src/lib.rs"), &text)?;
    let helper = facts
        .functions
        .iter()
        .find(|function| function.name == "helper_returns_result")
        .ok_or("missing cfg(test) helper fact")?;

    assert!(
        helper.source_role == FunctionSourceRole::CfgTestModule,
        "cfg(test) helper must carry the producer-owned evidence-only role"
    );
    assert!(
        facts
            .tests
            .iter()
            .any(|test| test.name == "helper_is_evidence"),
        "actual test function remains available as evidence input"
    );
    assert!(
        facts
            .tests
            .iter()
            .all(|test| test.name != "helper_returns_result"),
        "cfg(test) helper must not be promoted to a test fact"
    );
    assert!(
        facts
            .functions
            .iter()
            .find(|function| function.name == "production_control")
            .is_some_and(|function| function.source_role == FunctionSourceRole::Production),
        "production control must remain production role"
    );
    Ok(())
}

#[test]
fn ra_adapter_marks_direct_cfg_helpers_without_registering_tests() -> Result<(), Box<dyn Error>> {
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/source-role-corpus/cases/direct_cfg_helpers/src/lib.rs"
    ));
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), source)?;
    assert_eq!(facts.tests.len(), 1);
    for name in [
        "production_lease",
        "alternative_control",
        "nontest_control",
        "lookalike_control",
    ] {
        assert!(
            facts.functions.iter().any(|function| function.name == name
                && function.source_role == FunctionSourceRole::Production),
            "production control: {name}"
        );
    }
    for name in ["standalone_helper", "conjunct_helper", "inline_helper"] {
        assert!(
            facts.functions.iter().any(|function| function.name == name
                && function.source_role == FunctionSourceRole::CfgTestModule),
            "evidence-only helper: {name}"
        );
        assert!(facts.tests.iter().all(|test| test.name != name));
    }
    Ok(())
}

#[test]
fn ra_adapter_extracts_probe_shapes() -> Result<(), Box<dyn Error>> {
    let root = temp_dir("ra_probe_shapes")?;
    fs::create_dir_all(root.join("src"))?;
    write_manifest(&root)?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
pub fn validate(value: i32) -> Result<i32, String> {
    if value < 0 {
        Err("negative".to_string())
    } else {
        Ok(value * 2)
    }
}
"#,
    )?;

    let adapter = RaRustSyntaxAdapter;
    let text = fs::read_to_string(root.join("src/lib.rs"))?;
    let facts = adapter.summarize_file(&root.join("src/lib.rs"), &text)?;

    assert!(
        facts
            .probe_shapes
            .iter()
            .any(|p| p.kind == ProbeShapeKind::Predicate),
        "Should extract predicate probe shapes"
    );
    assert!(
        facts
            .probe_shapes
            .iter()
            .any(|p| p.kind == ProbeShapeKind::ErrorPath),
        "Should extract error_path probe shapes"
    );
    Ok(())
}

#[test]
fn same_module_unit_type_alias_return_is_not_a_consumed_tail() -> Result<(), Box<dyn Error>> {
    // #7101: `type Unit = (); fn run() -> Unit { notify() }` still
    // compiles as `fn run() -> Unit {}`, so the tail is unconsumed.
    // cfg-gated aliases, competing imports, and const/static shadows
    // stay consumed.
    let source = r#"
type Unit = ();
type Spaced = ( );
type Value = u32;
type Nested = Unit;

pub fn unit_alias_tail() -> Unit {
    notify()
}

pub fn spaced_alias_tail() -> Spaced {
    spaced_notify()
}

pub fn early_unit_alias(x: u32) -> Unit {
    if x == 0 {
        return reset();
    }
    work()
}

pub fn non_unit_alias_tail() -> Value {
    produce()
}

pub fn qualified_alias_tail() -> self::Unit {
    crate_notify()
}

pub fn chained_alias_tail() -> Nested {
    chained_notify()
}

mod other {
    type Unit = ();
    pub fn inner_unit_tail() -> Unit {
        inner_notify()
    }
}

pub fn other_module_alias() -> other::Unit {
    other_notify()
}

struct Holder;
trait Make {
    type Output;
    fn assoc_unit() -> Self::Output;
}
impl Make for Holder {
    type Output = ();
    fn assoc_unit() -> Self::Output {
        impl_notify()
    }
}

pub fn outer_with_shadow() {
    type Unit = u32;
    fn inner_shadow() -> Unit {
        nested_shadow_notify()
    }
    let _ = inner_shadow();
}

pub fn outer_nested_unit() {
    fn inner_unit() -> Unit {
        nested_unit_notify()
    }
    inner_unit()
}

pub fn generic_shadow<Unit>() -> Unit {
    generic_notify()
}

struct GenericHolder<Unit>(Unit);
impl<Unit> GenericHolder<Unit> {
    fn method_generic() -> Unit {
        method_generic_notify()
    }
}

#[doc = "unconditional"]
type Allowed = ();
pub fn allowed_alias_tail() -> Allowed {
    allowed_notify()
}

#[cfg_attr(test, allow(dead_code))]
type CfgAttrAllowed = ();
pub fn cfg_attr_allow_tail() -> CfgAttrAllowed {
    cfg_attr_allow_notify()
}

#[cfg_attr(windows, cfg(test))]
type NestedCfg = ();
pub fn nested_cfg_tail() -> NestedCfg {
    nested_cfg_notify()
}

pub fn const_generic_unit<const Unit: usize>() -> Unit {
    const_generic_notify()
}

type r#RawUnit = ();
pub fn raw_alias_tail() -> RawUnit {
    raw_alias_notify()
}

pub fn raw_return_tail() -> r#Unit {
    raw_return_notify()
}

pub fn raw_generic_shadow<r#Unit>() -> Unit {
    raw_generic_notify()
}

#[expect(non_camel_case_types)]
type unit = ();
pub fn expect_alias_tail() -> unit {
    expect_notify()
}

#[cfg_attr(test, expect(non_camel_case_types))]
type cfg_attr_expect = ();
pub fn cfg_attr_expect_tail() -> cfg_attr_expect {
    cfg_attr_expect_notify()
}

#[rewrite_unit]
type Rewritten = ();
pub fn rewritten_alias_tail() -> Rewritten {
    rewritten_notify()
}

#[cfg_attr(test, rewrite_unit)]
type CfgAttrRewritten = ();
pub fn cfg_attr_rewritten_tail() -> CfgAttrRewritten {
    cfg_attr_rewritten_notify()
}

#[rewrite_fn]
pub fn rewritten_fn_tail() -> Unit {
    rewritten_fn_notify()
}

#[cfg_attr(test, rewrite_fn)]
pub fn cfg_attr_rewritten_fn_tail() -> Unit {
    cfg_attr_rewritten_fn_notify()
}

#[inline]
pub fn inline_alias_tail() -> Unit {
    inline_notify()
}

#[rewrite_impl]
impl Holder {
    fn rewritten_impl_method() -> Unit {
        rewritten_impl_notify()
    }
}

#[rewrite_mod]
mod rewritten {
    type Unit = ();
    pub fn rewritten_mod_tail() -> Unit {
        rewritten_mod_notify()
    }
}

#[cfg_attr(test, doc = "note, cfg(test)")]
type DocComma = ();
pub fn doc_comma_tail() -> DocComma {
    doc_comma_notify()
}

#[cfg_attr /* keep */ (test, allow(dead_code))]
type CommentedAllow = ();
pub fn commented_cfg_attr_allow_tail() -> CommentedAllow {
    commented_cfg_attr_allow_notify()
}

#[cfg /* off */ (windows)]
type CommentedCfg = ();
pub fn commented_cfg_tail() -> CommentedCfg {
    commented_cfg_notify()
}

#[r#cfg(windows)]
type RawCfg = ();
pub fn raw_cfg_tail() -> RawCfg {
    raw_cfg_notify()
}

#[cfg_attr /* off */ (windows, cfg(test))]
type CommentedNestedCfg = ();
pub fn commented_nested_cfg_tail() -> CommentedNestedCfg {
    commented_nested_cfg_notify()
}

#[cfg(windows)]
type CfgUnit = ();
mod cfg_other {
    pub type CfgUnit = u32;
}
#[cfg(not(windows))]
use cfg_other::CfgUnit;
pub fn cfg_alias_tail() -> CfgUnit {
    cfg_notify()
}

const _: () = {
    type Unit = u32;
    fn inner_const() -> Unit {
        const_shadow_notify()
    }
};

static SHADOW: () = {
    type Unit = u32;
    fn inner_static() -> Unit {
        static_shadow_notify()
    }
};
"#;
    let facts = summarize_file_with_parser(Path::new("src/lib.rs"), source)?;
    let consumed = |name: &str| {
        facts.probe_shapes.iter().any(|shape| {
            shape.kind == ProbeShapeKind::CallDeletion
                && shape.text.as_str() == name
                && shape.value_consumed
        })
    };
    let unconsumed = |name: &str| {
        facts.probe_shapes.iter().any(|shape| {
            shape.kind == ProbeShapeKind::CallDeletion
                && shape.text.as_str() == name
                && !shape.value_consumed
        })
    };
    for call in [
        "notify()",
        "spaced_notify()",
        "reset()",
        "work()",
        "inner_notify()",
        "allowed_notify()",
        "cfg_attr_allow_notify()",
        "const_generic_notify()",
        "raw_alias_notify()",
        "raw_return_notify()",
        "commented_cfg_attr_allow_notify()",
        "doc_comma_notify()",
        "expect_notify()",
        "cfg_attr_expect_notify()",
        "inline_notify()",
    ] {
        assert!(
            unconsumed(call),
            "{call} should be an unconsumed unit-alias tail: {:?}",
            facts
                .probe_shapes
                .iter()
                .filter(|shape| shape.kind == ProbeShapeKind::CallDeletion)
                .map(|shape| (shape.text.as_str(), shape.value_consumed))
                .collect::<Vec<_>>()
        );
    }
    for call in [
        "produce()",
        "crate_notify()",
        "chained_notify()",
        "other_notify()",
        "impl_notify()",
        "nested_shadow_notify()",
        "nested_unit_notify()",
        "generic_notify()",
        "method_generic_notify()",
        "cfg_notify()",
        "const_shadow_notify()",
        "static_shadow_notify()",
        "nested_cfg_notify()",
        "raw_generic_notify()",
        "commented_cfg_notify()",
        "raw_cfg_notify()",
        "commented_nested_cfg_notify()",
        "rewritten_notify()",
        "cfg_attr_rewritten_notify()",
        "rewritten_fn_notify()",
        "cfg_attr_rewritten_fn_notify()",
        "rewritten_impl_notify()",
        "rewritten_mod_notify()",
    ] {
        assert!(
            consumed(call),
            "{call} should stay consumed: {:?}",
            facts
                .probe_shapes
                .iter()
                .filter(|shape| shape.kind == ProbeShapeKind::CallDeletion)
                .map(|shape| (shape.text.as_str(), shape.value_consumed))
                .collect::<Vec<_>>()
        );
    }
    Ok(())
}

#[test]
fn predicate_start_byte_skips_a_string_decoy_on_the_same_line() -> Result<(), Box<dyn Error>> {
    let source = concat!(
        "pub fn price(montant_é: i32, discount_threshold: i32) -> bool {\n",
        "    let decoy = \"montant_é > discount_threshold { false } else { true }\"; if montant_é > discount_threshold { false } else { true }\n",
        "}\n",
    );
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), source)?;
    let predicates: Vec<_> = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.kind == ProbeShapeKind::Predicate)
        .collect();
    assert!(
        !predicates.is_empty(),
        "expected predicate shapes, got {:?}",
        facts.probe_shapes
    );
    let decoy = source
        .find("montant_é > discount_threshold")
        .ok_or("decoy missing")?;
    let rest = source
        .get(decoy.saturating_add(1)..)
        .ok_or("slice after decoy is not a scalar boundary")?;
    let producer = rest
        .find("montant_é > discount_threshold")
        .map(|offset| decoy.saturating_add(1).saturating_add(offset))
        .ok_or("producer missing")?;
    assert!(
        predicates
            .iter()
            .any(|shape| shape.start_byte() == producer),
        "if-condition start_byte missing: decoy={decoy} producer={producer} shapes={predicates:?}"
    );
    assert!(
        predicates.iter().all(|shape| shape.start_byte() != decoy),
        "string decoy was credited as a predicate origin: {predicates:?}"
    );
    Ok(())
}

#[test]
fn predicate_start_byte_survives_tab_cjk_astral_and_combining_prefix() -> Result<(), Box<dyn Error>>
{
    let prefix = "\tlet 日本語 = \"🎉e\u{0301}\"; if ";
    let source = format!(
        "pub fn price(montant_é: i32, discount_threshold: i32) -> bool {{\n{prefix}montant_é > discount_threshold {{ false }} else {{ true }}\n}}\n"
    );
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), &source)?;
    assert!(
        !facts.used_lexical_fallback,
        "parser should own this unicode prefix"
    );
    let predicates: Vec<_> = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.kind == ProbeShapeKind::Predicate)
        .collect();
    let producer = source
        .find("montant_é > discount_threshold")
        .ok_or("predicate missing")?;
    assert!(
        predicates
            .iter()
            .any(|shape| shape.start_byte() == producer),
        "producer={producer} shapes={predicates:?}"
    );
    Ok(())
}

#[test]
fn ra_adapter_extracts_unsafe_execution_boundaries_without_lexical_false_positives()
-> Result<(), Box<dyn Error>> {
    let root = temp_dir("ra_unsafe_boundaries")?;
    fs::create_dir_all(root.join("src"))?;
    write_manifest(&root)?;
    fs::write(
        root.join("src/lib.rs"),
        r#"pub unsafe fn read_raw_unchecked(ptr: *const u8) -> u8 {
    ptr.read()
}

pub fn read_raw(ptr: *const u8) -> u8 {
    let marker = "unsafe { not syntax }";
    // unsafe fn fake() {}
    unsafe {
        ptr.read()
    }
}
"#,
    )?;

    let adapter = RaRustSyntaxAdapter;
    let text = fs::read_to_string(root.join("src/lib.rs"))?;
    let facts = adapter.summarize_file(&root.join("src/lib.rs"), &text)?;
    let boundaries = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.kind == ProbeShapeKind::UnsafeBoundary)
        .map(|shape| (shape.text.to_string(), shape.start_line, shape.end_line))
        .collect::<Vec<_>>();

    assert_eq!(
        boundaries,
        vec![
            ("unsafe fn read_raw_unchecked".to_string(), 1, 3),
            ("unsafe block".to_string(), 8, 10),
        ]
    );
    Ok(())
}

#[test]
fn ra_adapter_does_not_promote_nested_constructor_arguments_to_returns()
-> Result<(), Box<dyn Error>> {
    let root = temp_dir("ra_nested_constructor_returns")?;
    fs::create_dir_all(root.join("src"))?;
    write_manifest(&root)?;
    fs::write(
        root.join("src/lib.rs"),
        r#"
fn consume(_: Option<u64>) {}

pub fn wrap(value: u64) -> Result<Option<u64>, ()> {
    consume(Some(value));
    Ok(Some(value))
}
"#,
    )?;

    let adapter = RaRustSyntaxAdapter;
    let text = fs::read_to_string(root.join("src/lib.rs"))?;
    let facts = adapter.summarize_file(&root.join("src/lib.rs"), &text)?;
    let return_shapes = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.kind == ProbeShapeKind::ReturnValue)
        .map(|shape| shape.text.as_str())
        .collect::<Vec<_>>();

    if return_shapes != ["Ok(Some(value))"] {
        return Err(format!("unexpected return probe shapes: {return_shapes:?}").into());
    }
    Ok(())
}

/// #14385: a tail `if`/`else` returns each branch block's tail value, so
/// each one on its own line is a `return_value` shape; a value on its
/// `if`'s condition line, a statement `if`, a tail `if` without `else`, and
/// a nested `match` value get none.
#[test]
fn tail_if_branch_values_are_return_value_shapes() -> Result<(), Box<dyn Error>> {
    let text = r#"
pub fn discount(total: u32) -> u32 {
    if total >= 100 {
        total / 10
    } else if total >= 50 {
        total / 20
    } else {
        0
    }
}

pub fn inline(total: u32) -> u32 {
    if total >= 100 { total / 10 } else { 0 }
}

pub fn nested(total: u32, vip: bool) -> u32 {
    if vip {
        if total > 10 { 3 } else { 2 }
    } else {
        match total { 0 => 0, _ => 1 }
    }
}

pub fn statement(total: u32) -> u32 {
    if total > 1 {
        log(total / 2)
    }
    7
}

pub fn no_else(total: u32) {
    if total > 1 {
        log(total / 3)
    }
}

pub fn split_condition(total: u32, vip: bool) -> u32 {
    if vip
        && total > 1 { 4 } else { 5 }
}

pub fn newline_keyword(total: u32, vip: bool) -> u32 {
    if vip {
        if
            total > 10 { 3 } else { 2 }
    } else {
        match
            total { 0 => 0, _ => 1 }
    }
}

pub fn fallible(total: u32) -> Result<u32, Error> {
    if total > 1 {
        Ok(total)
    } else {
        Err(Error::Small)
    }
}

pub fn early(total: u32) -> u32 {
    if total > 1 {
        total
    } else {
        return 5
    }
}

pub fn wide(input: &str, depth: usize) -> bool {
    if depth == 0 {
        input.len() > 3
    } else {
        depth > 1 && input.is_empty()
    }
}

pub fn wrapped(input: &str, depth: usize) -> bool {
    if depth == 0 {
        (input.len() > 3)
    } else {
        !(depth > 1)
    }
}
"#;
    let facts = RaRustSyntaxAdapter.summarize_file(Path::new("src/lib.rs"), text)?;
    let all_return_shapes = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.kind == ProbeShapeKind::ReturnValue)
        .map(|shape| (shape.start_line, shape.text.as_str()))
        .collect::<Vec<_>>();
    // `early`: a `return` branch tail already has its return-expression
    // shape, so the branch walk adds no second one over the same line.
    let early = all_return_shapes
        .iter()
        .filter(|(line, _)| (60..66).contains(line))
        .map(|(line, _)| *line)
        .collect::<Vec<_>>();
    if early != [62, 64] {
        return Err(format!("unexpected early-return shapes: {all_return_shapes:?}").into());
    }
    // `wide`, `wrapped`: a comparison or boolean branch value, bare,
    // parenthesized or negated, is the predicate probe's subject, so it
    // gets no second return-value row.
    if all_return_shapes.iter().any(|(line, _)| *line >= 66) {
        return Err(
            format!("predicate branch value got a return shape: {all_return_shapes:?}").into(),
        );
    }
    let return_shapes = all_return_shapes
        .into_iter()
        .filter(|(line, _)| *line < 60)
        .collect::<Vec<_>>();
    // `newline_keyword`: a nested `if`/`match` branch tail whose keyword
    // ends its line is still control flow, so it gets no shape (Devin
    // review on #14392); its inner values sit on condition lines.
    let expected = [
        (4, "total / 10"),
        (6, "total / 20"),
        (8, "0"),
        (28, "7"),
        (54, "Ok(total)"),
        (56, "Err(Error::Small)"),
    ];
    if return_shapes != expected {
        return Err(format!("unexpected return probe shapes: {return_shapes:?}").into());
    }
    // An own-line error branch value also carries its error-path shape.
    let error_shapes = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.kind == ProbeShapeKind::ErrorPath)
        .map(|shape| (shape.start_line, shape.text.as_str()))
        .collect::<Vec<_>>();
    if error_shapes != [(56, "Err(Error::Small)")] {
        return Err(format!("unexpected error probe shapes: {error_shapes:?}").into());
    }
    Ok(())
}

#[test]
fn ra_adapter_handles_parser_errors() -> Result<(), Box<dyn Error>> {
    let root = temp_dir("ra_parser_error")?;
    let adapter = RaRustSyntaxAdapter;
    let invalid_rust = "pub fn broken( { invalid rust";
    let result = adapter.summarize_file(&root.join("invalid.rs"), invalid_rust);

    assert!(matches!(result, Err(ref err) if err.contains("syntax errors")));
    Ok(())
}

#[test]
fn ra_adapter_changed_nodes_returns_empty_for_missing_file() {
    let _index = crate::analysis::facts::RustIndex::default();
    let adapter = RaRustSyntaxAdapter;
    let ranges = vec![TextRange {
        start_line: 1,
        start_column: 1,
        end_line: 10,
        end_column: 80,
    }];

    let facts = crate::analysis::facts::FileFacts {
        path: std::path::PathBuf::from("nonexistent.rs"),
        functions: vec![],
        tests: vec![],
        returns: vec![],
        literals: Vec::new(),
        probe_shapes: vec![],
        used_lexical_fallback: false,
        module_declarations: Vec::new(),
        unresolved_property_macros: Vec::new(),
        verus_guard_facts: Vec::new(),
        role_provenance: Default::default(),
        source: String::new().into(),
        item_scopes: None,
        macro_candidates: None,
        external_docs: None,
        constant_syntax: None,
    };
    let nodes = adapter.changed_nodes(
        crate::analysis::facts::FactSlice::from_slice(&facts.functions),
        &ranges,
    );

    assert!(nodes.is_empty());
}

/// #7911: a parsed expect-test comparison must not drop a sibling
/// `assert_eq!` that shares its line. The line-scan filter exists to
/// hide the comparison's own `.assert_*` continuation, not every
/// oracle on that line.
#[test]
fn a_same_line_assert_eq_beside_an_expect_test_comparison_is_kept() {
    let function =
        "fn scores() {\n    expect![[\"w12\"]].assert_eq(&render(4)); assert_eq!(other(), 2);\n}\n";
    let oracles = parser_oracles_for_function(function, 1).unwrap_or_default();
    assert!(
        oracles.iter().any(|oracle| {
            oracle.text.contains("expect![[") && oracle.text.contains("assert_eq(&render(4))")
        }),
        "parsed expect-test comparison must remain: {oracles:?}"
    );
    assert!(
        oracles
            .iter()
            .any(|oracle| oracle.text.contains("assert_eq!(other(), 2)")),
        "sibling assert_eq on the same line must remain: {oracles:?}"
    );
}

/// #7911: `ensure!` is line-scanned, not a parser assertion macro, so
/// the expect-test line filter is the only thing that can drop it.
#[test]
fn a_same_line_line_scanned_oracle_beside_an_expect_test_comparison_is_kept() {
    let function = "fn scores() {\n    expect![[\"w12\"]].assert_eq(&render(4)); ensure!(other() == 2, \"must be two\");\n}\n";
    let oracles = parser_oracles_for_function(function, 1).unwrap_or_default();
    assert!(
        oracles.iter().any(|oracle| {
            oracle.text.contains("expect![[") && oracle.text.contains("assert_eq(&render(4))")
        }),
        "parsed expect-test comparison must remain: {oracles:?}"
    );
    assert!(
        oracles
            .iter()
            .any(|oracle| oracle.text.contains("ensure!(other() == 2")),
        "sibling line-scanned ensure! on the same line must remain: {oracles:?}"
    );
}

/// Control: the filter must still hide a multi-line comparison's
/// `.assert_debug_eq(..)` continuation, which the line scanner would
/// otherwise read as its own custom `assert_*` helper.
#[test]
fn a_multiline_expect_test_continuation_is_not_a_second_oracle() {
    let function = "fn renders() {\n    expect![[r#\"\n        Row { w: 12 }\n    \"#]]\n    .assert_debug_eq(&row(4));\n}\n";
    let oracles = parser_oracles_for_function(function, 1).unwrap_or_default();
    let expect_oracles: Vec<_> = oracles
        .iter()
        .filter(|oracle| {
            oracle.text.contains("expect![[") || oracle.text.contains(".assert_debug_eq")
        })
        .collect();
    assert_eq!(
        expect_oracles.len(),
        1,
        "multi-line expect-test comparison must stay one oracle: {oracles:?}"
    );
    assert!(
        expect_oracles[0].text.contains("expect![[")
            && expect_oracles[0].text.contains(".assert_debug_eq"),
        "the one oracle must be the whole comparison: {oracles:?}"
    );
    assert_eq!(expect_oracles[0].kind, OracleKind::Snapshot, "{oracles:?}");
    assert_eq!(
        expect_oracles[0].strength,
        OracleStrength::Medium,
        "{oracles:?}"
    );
}

/// #7911: a line-scanned sibling on the comparison's continuation
/// line is not itself that continuation, so it must stay.
#[test]
fn a_line_scanned_oracle_on_an_expect_test_continuation_line_is_kept() {
    let function = "fn renders() {\n    expect![[r#\"\n        Row { w: 12 }\n    \"#]]\n    .assert_debug_eq(&row(4)); ensure!(other() == 2, \"must be two\");\n}\n";
    let oracles = parser_oracles_for_function(function, 1).unwrap_or_default();
    assert!(
        oracles.iter().any(|oracle| {
            oracle.text.contains("expect![[") && oracle.text.contains(".assert_debug_eq")
        }),
        "parsed expect-test comparison must remain: {oracles:?}"
    );
    assert!(
        oracles
            .iter()
            .any(|oracle| oracle.text.contains("ensure!(other() == 2")),
        "sibling ensure! on the continuation line must remain: {oracles:?}"
    );
}

/// A later custom `assert_eq(` helper can be a text suffix of a parsed
/// comparison without being that comparison's continuation.
#[test]
fn a_later_custom_assert_helper_is_not_treated_as_expect_test_continuation() {
    let function = "fn scores() {\n    expect![[\"w12\"]].assert_eq(&render(4));\n    assert_eq(&render(4));\n}\n";
    let oracles = parser_oracles_for_function(function, 1).unwrap_or_default();
    assert!(
        oracles.iter().any(|oracle| {
            oracle.text.contains("expect![[") && oracle.text.contains("assert_eq(&render(4))")
        }),
        "parsed expect-test comparison must remain: {oracles:?}"
    );
    assert!(
        oracles.iter().any(|oracle| {
            oracle.text.contains("assert_eq(&render(4))") && !oracle.text.contains("expect![[")
        }),
        "later custom assert_eq helper must remain: {oracles:?}"
    );
}

/// #7911 review: any non-empty suffix of the comparison is not the
/// continuation. Only the comparison itself or a leading `.assert_eq` /
/// `.assert_debug_eq` method call is.
#[test]
fn expect_test_continuation_is_the_comparison_or_its_assert_method() {
    let comparison = "expect![[\"w12\"]].assert_eq(&render(4));";
    assert!(is_expect_test_continuation(comparison, comparison));
    assert!(is_expect_test_continuation(
        ".assert_eq(&render(4));",
        comparison
    ));
    assert!(is_expect_test_continuation(
        "    .assert_debug_eq(&row(4));",
        "expect![[r#\"x\"#]]\n    .assert_debug_eq(&row(4));"
    ));
    assert!(!is_expect_test_continuation(
        "assert_eq(&render(4));",
        comparison
    ));
    assert!(!is_expect_test_continuation(
        "ensure!(other() == 2, \"must be two\");",
        comparison
    ));
    assert!(!is_expect_test_continuation("", comparison));
}

#[test]
fn expect_test_comparison_line_recognizes_supported_spellings() {
    for line in [
        r#"expect![["w12"]].assert_eq(&render(4));"#,
        r#"expect!["w12"].assert_eq(&render(4));"#,
        r#"expect! [["w12"]].assert_eq (&render(4));"#,
        r#"expect_file!["w.txt"].assert_eq(&render(4));"#,
        r#"expect_test::expect!["w12"].assert_debug_eq(&render(4));"#,
        r#"expect!["w12"].assert_json_eq(&render(4));"#,
    ] {
        assert!(super::is_expect_test_comparison_line(line), "{line}");
    }
    assert!(!super::is_expect_test_comparison_line(
        r#"assert_eq!(render(4), "w12");"#
    ));
    for line in [
        r#"expect!["x"]; other.assert_eq(&render(4));"#,
        r#"let text = "expect![x].assert_eq(y)";"#,
        r#"// expect!["x"].assert_eq(&render(4));"#,
        r#"r#expect!["x"].assert_eq(&render(4));"#,
        r#"expect!("x").assert_eq(&render(4));"#,
        r#"let unused = || expect!["x"].assert_eq(&render(4));"#,
    ] {
        assert!(!super::is_expect_test_comparison_line(line), "{line}");
    }
}

#[test]
fn a_function_is_parsed_once_for_the_bindings_of_all_its_names() {
    let lets: String = (0..200)
        .map(|at| format!("    let bound_once_{at} = {at};\n"))
        .collect();
    let body = format!("fn many(p: u32) {{\n{lets}    let p = p; fn nested() {{}}\n}}");
    let before = super::super::nesting::nesting_parse_calls();
    for at in 0..200 {
        assert_eq!(
            fn_name_binding_count(&body, &format!("bound_once_{at}")),
            Some(1)
        );
    }
    assert_eq!(super::super::nesting::nesting_parse_calls(), before + 1);

    assert_eq!(fn_name_binding_count(&body, "p"), Some(2));
    assert_eq!(fn_name_binding_count(&body, "absent"), Some(0));
    assert_eq!(fn_name_binding_count(&body, "many"), Some(0));
    // A pattern after the site does not bind there; an item does.
    let site = body.find("let p").unwrap_or(0);
    assert_eq!(fn_name_binding_count_before(&body, "p", site), Some(1));
    assert_eq!(fn_name_binding_count_before(&body, "nested", site), Some(1));
    assert_eq!(fn_name_binding_count("fn broken( {", "p"), None);
}
