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

/// `exports.wide = function ..` is the value of the slot `wide`, also beside a
/// plain declaration, as in express's `lib/utils.js` (#23588).
#[test]
fn an_inline_export_keeps_its_tests_beside_other_declarations() -> Result<(), String> {
    let class = |label: &str, source: &str| -> Result<ExposureClass, String> {
        let root = ts_unique_tempdir(label)?;
        ts_write_file(&root.join("lib/utils.js"), source)?;
        ts_write_file(
            &root.join("package.json"),
            "{\"name\":\"r\",\"version\":\"1.0.0\",\"devDependencies\":{\"mocha\":\"10\"}}\n",
        )?;
        ts_write_file(
            &root.join("test/utils.js"),
            "const assert = require('node:assert');\nconst utils = require('../lib/utils');\n\ndescribe('wide', function () {\n  it('adds', function () {\n    assert.strictEqual(utils.wide(1), 2);\n  });\n});\n",
        )?;
        let changed = "return n + 1;";
        let line = source.lines().position(|line| line.contains(changed));
        let line = line.ok_or_else(|| format!("{label}: no changed line"))? + 1;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[changed_with_lines(
                "lib/utils.js",
                &[(line, &format!("  {changed}"))],
            )],
        );
        let _ = std::fs::remove_dir_all(&root);
        let found = result?.findings.into_iter().next();
        Ok(found
            .ok_or_else(|| format!("{label}: expected a finding"))?
            .class)
    };
    let named = "exports.wide = function wide(n) {\n  return n + 1;\n};\n";
    let arrow = "module.exports.wide = (n) => {\n  return n + 1;\n};\n";
    for (label, source) in [
        ("cjs-slot-alone", named.to_string()),
        (
            "cjs-slot-require",
            format!("var etag = require('etag');\n\n{named}"),
        ),
        (
            "cjs-slot-function",
            format!("{named}\nfunction other() {{\n  return 1;\n}}\n"),
        ),
        ("cjs-slot-arrow", format!("const size = 1;\n\n{arrow}")),
        (
            "cjs-slot-module-mark",
            format!(
                "Object.defineProperty(exports, '__esModule', {{ value: true }});\nconst size = 1;\n{named}"
            ),
        ),
        (
            "cjs-slot-script",
            format!(
                "const size = 1;\n{named}\nif (require.main === module) {{\n  exports.wide(1);\n}}\n"
            ),
        ),
        (
            "cjs-slot-whole-before",
            format!(
                "function make() {{\n  return 1;\n}}\nexports = module.exports = make;\n{named}"
            ),
        ),
    ] {
        assert_eq!(class(label, &source)?, ExposureClass::Exposed, "{label}");
    }
    // The slot may hold another value when the test runs.
    for (label, tail) in [
        (
            "cjs-slot-in-function",
            "function swap() {\n  exports.wide = () => 2;\n}\nswap();\n",
        ),
        (
            "cjs-slot-whole-in-function",
            "function swap() {\n  module.exports = { wide: () => 2 };\n}\nswap();\n",
        ),
        (
            "cjs-slot-computed",
            "for (const key of ['wide']) {\n  exports[key] = () => 2;\n}\nfunction other() {}\n",
        ),
        (
            "cjs-slot-assigned",
            "function other() {}\nObject.assign(exports, { wide: () => 2 });\n",
        ),
        ("cjs-slot-alias", "const e = exports;\ne.wide = () => 2;\n"),
        (
            "cjs-slot-module-alias",
            "const m = module;\nm.exports.wide = () => 2;\n",
        ),
        (
            "cjs-slot-module-taken",
            "const other = 1;\nconst { exports: e } = module;\nObject.assign(e, { wide: () => 2 });\n",
        ),
        ("cjs-slot-this", "const other = 1;\nthis.wide = () => 2;\n"),
        (
            "cjs-slot-array",
            "const other = 1;\n[exports.wide] = [() => 2];\n",
        ),
        (
            "cjs-slot-loop",
            "const other = 1;\nfor (exports.wide of [() => 2]) ;\n",
        ),
        (
            "cjs-slot-getter",
            "const get = () => exports;\nget()['wide'] = () => 2;\n",
        ),
        (
            "cjs-slot-whole-after",
            "function other() {}\nmodule.exports = { wide: other };\n",
        ),
        (
            "cjs-slot-whole-after-spread",
            "function other() {}\nmodule.exports = { ...exports, wide: other };\n",
        ),
        (
            "cjs-slot-whole-after-both",
            "function other() {}\nexports = module.exports = { wide: other };\n",
        ),
        (
            "cjs-slot-defined",
            "const other = 1;\nObject.defineProperty(exports, 'wide', { value: () => 2 });\n",
        ),
    ] {
        let found = class(label, &format!("{named}\n{tail}"))?;
        assert_ne!(found, ExposureClass::Exposed, "{label}");
    }
    // `exports` is still the first object, which nobody loads.
    let detached = format!("function other() {{}}\nmodule.exports = {{ wide: other }};\n{named}");
    let found = class("cjs-slot-detached", &detached)?;
    assert_ne!(found, ExposureClass::Exposed, "cjs-slot-detached");
    // The slot holds another function, and the declaration is not exported.
    let hidden = "function wide(n) {\n  return n + 1;\n}\n\nexports.wide = function (n) {\n  return 2;\n};\n";
    assert_eq!(
        class("cjs-slot-hidden", hidden)?,
        ExposureClass::NoStaticPath
    );
    Ok(())
}
