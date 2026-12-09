//! A module-scope value whose module a test loads for its side effect reads
//! `static_unknown` with a load caveat, not `no_static_path` (#17558).

use super::super::module_load_reach::load_call_specifiers;
use super::*;

const SRC: &str = "const args = process.argv.slice(2);\nconst watch = !args.includes(\"--updateSnapshot\") ? [\"--watch\"] : [];\nrequire(\"../runner\").run([...watch, ...args]);\n";

fn watch_finding(label: &str, test: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/scripts/cli.js"), SRC)?;
    ts_write_file(
        &root.join("src/runner.js"),
        "module.exports = { run() {} };\n",
    )?;
    ts_write_file(&root.join("src/__tests__/script.test.js"), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/scripts/cli.js",
            &[(2, "const watch = true ? [\"--watch\"] : [];")],
        )],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 2)
        .ok_or_else(|| format!("{label}: missing finding"))
}

#[test]
fn a_test_that_requires_the_module_makes_the_value_unknown() -> Result<(), String> {
    for (label, load) in [
        ("load-require", "require(\"../scripts/cli\");"),
        ("load-import", "await import('../scripts/cli');"),
    ] {
        let test = format!(
            "jest.mock(\"../runner\", () => ({{ run: jest.fn() }}));\ntest(\"no watch\", async () => {{\n  {load}\n  expect(require(\"../runner\").run).toHaveBeenCalledWith([]);\n}});\n"
        );
        let finding = watch_finding(label, &test)?;
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
        let text = finding.missing.join("\n");
        assert!(
            text.contains("`watch` is a module-scope value that runs when its module loads")
                && text.contains("test `no watch`"),
            "{label}: {text}"
        );
    }
    Ok(())
}

#[test]
fn a_bare_import_of_the_module_makes_the_value_unknown() -> Result<(), String> {
    let test = "import \"../scripts/cli\";\ntest(\"loads\", () => {\n  expect(1).toBe(1);\n});\n";
    let finding = watch_finding("load-bare-import", test)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        finding
            .missing
            .join("\n")
            .contains("`import \"../scripts/cli\"`")
    );
    Ok(())
}

#[test]
fn a_test_that_mocks_or_skips_the_module_keeps_no_static_path() -> Result<(), String> {
    for (label, test) in [
        (
            "load-mocked",
            "jest.mock(\"../scripts/cli\", () => ({}));\ntest(\"mocked\", () => {\n  require(\"../scripts/cli\");\n  expect(1).toBe(1);\n});\n",
        ),
        (
            "load-other",
            "test(\"other\", () => {\n  require(\"../runner\");\n  expect(1).toBe(1);\n});\n",
        ),
        (
            "load-computed",
            "test(\"computed\", () => {\n  const name = \"../scripts/cli\";\n  require(name);\n  expect(1).toBe(1);\n});\n",
        ),
    ] {
        let finding = watch_finding(label, test)?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}

#[test]
fn load_calls_are_read_only_with_one_literal_argument() {
    let body = "require('./a');\nawait import(\"./b\");\nx.require('./c');\nmyrequire('./d');\nrequire(`./e`);\nrequire(`./${f}`);\nrequire('./g', 1);\nrequire ( './h' );\nimport.meta.url;";
    let found: Vec<String> = load_call_specifiers(body)
        .into_iter()
        .map(|(call, specifier)| format!("{call}:{specifier}"))
        .collect();
    assert_eq!(
        found,
        vec!["require:./a", "require:./e", "require:./h", "import:./b",]
    );
}
