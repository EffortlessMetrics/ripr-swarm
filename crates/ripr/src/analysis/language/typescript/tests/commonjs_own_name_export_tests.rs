//! #23409: a function that a CommonJS module exports whole and also under its
//! own name (`module.exports = triple; module.exports.triple = triple;`) is
//! reached both ways. Real-package origin: secure-json-parse, whose suite only
//! calls `j.parse(..)`; every fastify plugin exports itself like this.

use super::*;

const DECLARED: &str =
    "function triple(x) {\n  return x * 3;\n}\nfunction other(x) {\n  return x;\n}\n";
const CONST: &str =
    "const triple = (x) => {\n  return x * 3;\n};\nfunction other(x) {\n  return x;\n}\n";
const READS: [(&str, &str); 3] = [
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
    ] {
        for (read, test) in &READS[..2] {
            let label = format!("{label}-{read}");
            let class = class_for(&label, &format!("{DECLARED}{exports}"), test)?;
            assert_eq!(class, ExposureClass::NoStaticPath, "{label}");
        }
    }
    Ok(())
}
