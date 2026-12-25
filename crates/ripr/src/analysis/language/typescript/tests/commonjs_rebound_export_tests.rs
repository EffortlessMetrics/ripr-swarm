//! #17992: an export name the module binds to another value does not reach
//! the same-named declaration.
//!
//! `function price` is edited, but `module.exports = { price: flat }` hands
//! a test's `const { price } = require(...)` the function `flat`. Each row
//! below passed under `node --test` before and after the edit, yet read
//! `exposed`; each now reads `no_static_path`. The controls bind `price` to
//! itself, their tests fail after the edit, and they stay `exposed`.

use super::*;

const DECLARATIONS: &str =
    "function price(q) {\n  return q * 3;\n}\nfunction flat(q) {\n  return 6;\n}\n";
const CHANGED: &str = "  return q * 3;";

fn finding(label: &str, ext: &str, exports: &str, test_source: &str) -> Result<Finding, String> {
    let owner = format!("{DECLARATIONS}{exports}\n");
    let owner_path = format!("lib/calc.{ext}");
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join(&owner_path), &owner)?;
    ts_write_file(&root.join(format!("test/calc.test.{ext}")), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(&owner_path, &[(2, CHANGED)])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("price"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `price`"))?;
    // The subject really is the edited declaration, not `flat`.
    assert!(
        finding.evidence.iter().any(|line| line == "owner: price"),
        "{label}: {:?}",
        finding.evidence
    );
    Ok(finding)
}

fn commonjs_test(binding: &str) -> String {
    format!(
        "const test = require('node:test');\nconst assert = require('node:assert');\nconst {{ {binding} }} = require('../lib/calc');\ntest('price', () => {{\n  assert.strictEqual(price(2), 6);\n}});\n"
    )
}

const ESM_TEST: &str = "import test from 'node:test';\nimport assert from 'node:assert';\nimport { price } from '../lib/calc.mjs';\ntest('price', () => {\n  assert.strictEqual(price(2), 6);\n});\n";

const DEFAULT_TS_TEST: &str = "import calculate from '../lib/calc';\ntest('price', () => {\n  expect(calculate(2)).toBe(6);\n});\n";

#[test]
fn an_export_name_bound_to_another_value_does_not_credit_the_declaration() -> Result<(), String> {
    let named = commonjs_test("price");
    for (label, ext, exports, test) in [
        (
            "rebound-object-entry",
            "js",
            "module.exports = { price: flat, raw: price };",
            named.as_str(),
        ),
        (
            "rebound-later-member-write",
            "js",
            "module.exports = { price };\nmodule.exports.price = function (q) { return 6; };",
            named.as_str(),
        ),
        (
            "rebound-second-exports-write",
            "js",
            "exports.price = price;\nexports.price = (q) => 6;",
            named.as_str(),
        ),
        (
            "rebound-inline-arrow",
            "js",
            "module.exports = { price: (q) => 6 };",
            named.as_str(),
        ),
        (
            "rebound-whole-object-after-named",
            "js",
            "exports.price = price;\nmodule.exports = { price: (q) => 6 };",
            named.as_str(),
        ),
        (
            "rebound-conditional",
            "js",
            "module.exports = { price: process.env.RAW ? price : flat };",
            named.as_str(),
        ),
        (
            "rebound-esm-specifier",
            "mjs",
            "export { flat as price };",
            ESM_TEST,
        ),
        (
            "rebound-esm-dual-alias",
            "mjs",
            "export { price as raw, flat as price };",
            ESM_TEST,
        ),
    ] {
        let finding = finding(label, ext, exports, test)?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
        assert!(
            finding.related_tests.is_empty(),
            "{label}: {:?}",
            finding.related_tests
        );
    }
    Ok(())
}

#[test]
fn an_export_name_bound_to_the_declaration_still_credits_it() -> Result<(), String> {
    let named = commonjs_test("price");
    for (label, ext, exports, test) in [
        (
            "bound-object-shorthand",
            "js",
            "module.exports = { price, flat };",
            named.as_str(),
        ),
        (
            "bound-object-entry",
            "js",
            "module.exports = { price: price };",
            named.as_str(),
        ),
        (
            "bound-named-write",
            "js",
            "exports.price = price;",
            named.as_str(),
        ),
        (
            "bound-written-twice-to-itself",
            "js",
            "exports.price = price;\nmodule.exports = { price };",
            named.as_str(),
        ),
        // Another name rebound in the same module leaves `price` alone.
        (
            "bound-sibling-rebound",
            "js",
            "module.exports = { price, cost: flat };",
            named.as_str(),
        ),
        // A bare `exports.price` write after `module.exports` is reassigned
        // lands on the orphaned object; the import still gets `price`.
        (
            "bound-detached-exports-write",
            "js",
            "module.exports = { price };\nexports.price = flat;",
            named.as_str(),
        ),
        // A type-only export is erased and leaves the runtime default alone.
        (
            "bound-type-only-export",
            "ts",
            "export default price;\ntype Rate = number;\nexport type { Rate as price };",
            DEFAULT_TS_TEST,
        ),
        (
            "bound-esm-specifier",
            "mjs",
            "export { price, flat as cost };",
            ESM_TEST,
        ),
    ] {
        let finding = finding(label, ext, exports, test)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

/// #19408: `export { price as raw, flat as price }` through the reads that do
/// not name `price` in a named import: a namespace member, a dynamic import
/// and a barrel. Each row's truth is `node --test` on the edited module.
#[test]
fn a_rebound_esm_slot_is_read_the_same_through_every_import_form() -> Result<(), String> {
    let exports = "export { price as raw, flat as price };";
    let head = "import test from 'node:test';\nimport assert from 'node:assert';\n";
    for (label, body) in [
        (
            "namespace-slot",
            "import * as calc from '../lib/calc.mjs';\ntest('price', () => {\n  assert.strictEqual(calc.price(2), 6);\n});\n",
        ),
        (
            "dynamic-slot",
            "test('price', async () => {\n  const { price } = await import('../lib/calc.mjs');\n  assert.strictEqual(price(2), 6);\n});\n",
        ),
        (
            "dynamic-namespace-slot",
            "test('price', async () => {\n  const calc = await import('../lib/calc.mjs');\n  assert.strictEqual(calc.price(2), 6);\n});\n",
        ),
    ] {
        let finding = finding(label, "mjs", exports, &format!("{head}{body}"))?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
    }
    // The alias keeps reaching the declaration, at the weak reading it had
    // before the slots were recorded.
    let raw = finding(
        "raw-alias",
        "mjs",
        exports,
        &format!(
            "{head}import {{ raw }} from '../lib/calc.mjs';\ntest('t', () => {{\n  assert.strictEqual(raw(2), 6);\n}});\n"
        ),
    )?;
    assert_eq!(raw.class, ExposureClass::WeaklyExposed);
    assert!(!raw.related_tests.is_empty());
    for (import, reaches) in [("raw", true), ("price", false)] {
        let root = ts_unique_tempdir("rebound-barrel")?;
        ts_write_file(
            &root.join("lib/calc.mjs"),
            &format!("{DECLARATIONS}{exports}\n"),
        )?;
        ts_write_file(
            &root.join("lib/index.mjs"),
            "export { raw, price } from './calc.mjs';\n",
        )?;
        ts_write_file(
            &root.join("test/calc.test.mjs"),
            &format!(
                "{head}import {{ {import} }} from '../lib/index.mjs';\ntest('t', () => {{\n  assert.strictEqual({import}(2), 6);\n}});\n"
            ),
        )?;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[changed_with_lines("lib/calc.mjs", &[(2, CHANGED)])],
        );
        let _ = std::fs::remove_dir_all(&root);
        let findings = result?.findings;
        let [finding] = findings.as_slice() else {
            return Err(format!("{import}: expected one finding, got {findings:?}"));
        };
        assert_eq!(
            finding.class != ExposureClass::NoStaticPath,
            reaches,
            "{import} through a barrel: {:?}",
            finding.class
        );
    }
    Ok(())
}
