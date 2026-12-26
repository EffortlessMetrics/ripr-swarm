//! #17783: `exports.parse = function parse(s) {...}` is a same-module entry,
//! so a module-private value it reads (`var UNITS = /.../`) is reached through
//! the bounded entry relation (`static_unknown`, never `exposed`) instead of
//! reading `no_static_path`.

use super::*;

const READER: &str = "var UNITS = /^(\\d+)(kb|mb)$/;\n\nexports.parse = function parse(s) {\n  var m = UNITS.exec(s);\n  if (!m) return null;\n  return Number(m[1]) * (m[2] === 'kb' ? 1024 : 1048576);\n};\n";
const TEST: &str = "var assert = require('assert');\nvar parse = require('../index').parse;\n\ndescribe('parse', function () {\n  it('parses mb', function () {\n    assert.strictEqual(parse('2mb'), 2097152);\n  });\n});\n";

fn entry_names(source: &str, owner: &str) -> Vec<String> {
    extract_owners(Path::new("index.js"), source)
        .into_iter()
        .find(|candidate| candidate.name == owner)
        .map(|candidate| {
            candidate
                .module_entries
                .into_iter()
                .map(|entry| entry.name)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn an_inline_named_export_reads_a_private_value_as_an_entry() {
    assert_eq!(entry_names(READER, "UNITS"), vec!["parse"]);
    let arrow = "const UNITS = /x/;\nexports.parse = (s) => UNITS.exec(s);\n";
    assert_eq!(entry_names(arrow, "UNITS"), vec!["parse"]);
    let module_exports =
        "const UNITS = /x/;\nmodule.exports.parse = function (s) {\n  return UNITS.test(s);\n};\n";
    assert_eq!(entry_names(module_exports, "UNITS"), vec!["parse"]);
    // A private helper the inline export calls is reached the same way.
    let helper = "function units() { return /x/; }\nexports.parse = function parse(s) {\n  return units().exec(s);\n};\n";
    assert_eq!(entry_names(helper, "units"), vec!["parse"]);
}

#[test]
fn an_inline_export_the_file_can_replace_is_no_entry() {
    for (label, source) in [
        (
            "written twice",
            "const UNITS = /x/;\nexports.parse = function (s) {\n  return UNITS.test(s);\n};\nexports.parse = function (s) {\n  return s;\n};\n",
        ),
        (
            "whole export after",
            "const UNITS = /x/;\nexports.parse = function (s) {\n  return UNITS.test(s);\n};\nmodule.exports = {};\n",
        ),
        (
            "declaration holds the key",
            "const UNITS = /x/;\nfunction parse(s) {\n  return s;\n}\nexports.parse = function (s) {\n  return UNITS.test(s);\n};\n",
        ),
        (
            "written in a function",
            "const UNITS = /x/;\nexports.parse = function (s) {\n  return UNITS.test(s);\n};\nfunction swap() {\n  module.exports = {};\n}\n",
        ),
    ] {
        assert!(entry_names(source, "UNITS").is_empty(), "{label}");
    }
}

fn units_finding(label: &str, source: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("index.js"), source)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"r\",\"version\":\"1.0.0\"}\n",
    )?;
    ts_write_file(&root.join("test/parse.js"), TEST)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "index.js",
            &[(1, "var UNITS = /^(\\d+)(kb|gb)$/;")],
        )],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 1)
        .ok_or_else(|| format!("{label}: expected a finding on line 1"))
}

#[test]
fn a_private_var_read_by_an_inline_export_is_reached_never_exposed() -> Result<(), String> {
    let source = READER.replace("kb|mb", "kb|gb");
    let finding = units_finding("cjs-inline-reader", &source)?;
    assert_eq!(
        finding.class,
        ExposureClass::StaticUnknown,
        "{:?}",
        finding.missing
    );
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.name == "parse parses mb"),
        "{:?}",
        finding.related_tests
    );
    // A reassignment anywhere in the file leaves the value unreached.
    let reassigned =
        format!("{source}\nexports.reset = function reset() {{\n  UNITS = /x/;\n}};\n");
    let finding = units_finding("cjs-inline-reassigned", &reassigned)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}
