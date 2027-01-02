//! #23409: a function that a CommonJS module exports whole and also under its
//! own name (`module.exports = triple; module.exports.triple = triple;`) is
//! reached both ways. Real-package origin: secure-json-parse, whose suite only
//! calls `j.parse(..)`; every fastify plugin exports itself like this.

use super::*;

const DECLARED: &str =
    "function triple(x) {\n  return x * 3;\n}\nfunction other(x) {\n  return x;\n}\n";
const CONST: &str =
    "const triple = (x) => {\n  return x * 3;\n};\nfunction other(x) {\n  return x;\n}\n";
const READS: [(&str, &str); 5] = [
    (
        "member",
        "const k = require('../src/k.js');\ntest('t', () => {\n  expect(k.triple(2)).toBe(6);\n});\n",
    ),
    (
        "named",
        "const { triple } = require('../src/k.js');\ntest('t', () => {\n  expect(triple(2)).toBe(6);\n});\n",
    ),
    (
        "whole",
        "const t = require('../src/k.js');\ntest('t', () => {\n  expect(t(2)).toBe(6);\n});\n",
    ),
    (
        "renamed",
        "const { triple: t } = require('../src/k.js');\ntest('t', () => {\n  expect(t(2)).toBe(6);\n});\n",
    ),
    (
        "loaded",
        "test('t', async () => {\n  const { triple } = await import('../src/k.js');\n  expect(triple(2)).toBe(6);\n});\n",
    ),
];

fn class_for(label: &str, owner: &str, test_source: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/k.js"), owner)?;
    ts_write_file(&root.join("test/k.test.js"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/k.js", &[(2, "  return x * 3;")])],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .next()
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding"))
}

#[test]
fn a_whole_export_with_its_own_name_is_reached_both_ways() -> Result<(), String> {
    for (label, exports) in [
        (
            "own-name",
            "module.exports = triple;\nmodule.exports.triple = triple;\n",
        ),
        (
            "on-itself",
            "triple.triple = triple;\nmodule.exports = triple;\n",
        ),
        (
            "chained",
            "module.exports = triple;\nmodule.exports.default = module.exports.triple = triple;\n",
        ),
    ] {
        for (form, source) in [("declared", DECLARED), ("const", CONST)] {
            for (read, test) in READS {
                let label = format!("{label}-{form}-{read}");
                let class = class_for(&label, &format!("{source}{exports}"), test)?;
                assert_eq!(class, ExposureClass::Exposed, "{label}");
            }
        }
    }
    Ok(())
}

#[test]
fn a_name_that_may_hold_another_value_is_not_the_owner() -> Result<(), String> {
    for (label, exports) in [
        ("none", "module.exports = triple;\n"),
        (
            "another-value",
            "module.exports = triple;\nmodule.exports.triple = other;\n",
        ),
        (
            "written-twice",
            "module.exports = triple;\nmodule.exports.triple = triple;\nmodule.exports.triple = other;\n",
        ),
        (
            "thrown-away",
            "module.exports.triple = triple;\nmodule.exports = triple;\n",
        ),
        (
            "replaced-in-a-branch",
            "module.exports = triple;\nmodule.exports.triple = triple;\nif (process.env.OLD) module.exports = other;\n",
        ),
        (
            "assigned",
            "module.exports = triple;\nmodule.exports.triple = triple;\nObject.assign(triple, { triple: other });\n",
        ),
        (
            "computed",
            "module.exports = triple;\nmodule.exports.triple = triple;\ntriple['triple'] = other;\n",
        ),
        (
            "written-later",
            "module.exports = triple;\nmodule.exports.triple = triple;\nfunction swap() {\n  triple.triple = other;\n}\nswap();\n",
        ),
        (
            "reflected",
            "module.exports = triple;\nmodule.exports.triple = triple;\nReflect.set(module.exports, 'triple', other);\n",
        ),
        (
            "destructured",
            "module.exports = triple;\nmodule.exports.triple = triple;\n({ a: module.exports.triple } = { a: other });\n",
        ),
        (
            "listed",
            "module.exports = triple;\nmodule.exports.triple = triple;\n[module.exports.triple] = [other];\n",
        ),
        (
            "removed",
            "module.exports = triple;\nmodule.exports.triple = triple;\ndelete module.exports.triple;\nmodule.exports.__proto__ = { triple: other };\n",
        ),
    ] {
        for (read, test) in &READS[..2] {
            let label = format!("{label}-{read}");
            let class = class_for(&label, &format!("{DECLARED}{exports}"), test)?;
            assert_eq!(class, ExposureClass::NoStaticPath, "{label}");
        }
    }
    Ok(())
}

/// secure-json-parse looks for `"\\u005f.."` with a regular expression. Its text
/// is no code; the same letters in code still refuse the whole export.
#[test]
fn the_text_of_a_regular_expression_is_no_code() -> Result<(), String> {
    let exports = "module.exports = triple;\nmodule.exports.triple = triple;\n";
    for (label, line, expected) in [
        (
            "pattern-escape",
            "const RX = /\"\\\\u005f\"/;\n",
            ExposureClass::Exposed,
        ),
        (
            "pattern-word",
            "const RX = /module|eval/;\n",
            ExposureClass::Exposed,
        ),
        (
            "code-escape",
            "const \\u0061b = 1;\n",
            ExposureClass::NoStaticPath,
        ),
        (
            "after-the-pattern",
            "const RX = /x/; if (process.env.OLD) module.exports = other;\n",
            ExposureClass::NoStaticPath,
        ),
    ] {
        for (read, test) in &READS[..2] {
            let label = format!("{label}-{read}");
            let class = class_for(&label, &format!("{DECLARED}{exports}{line}"), test)?;
            assert_eq!(class, expected, "{label}");
        }
    }
    Ok(())
}
