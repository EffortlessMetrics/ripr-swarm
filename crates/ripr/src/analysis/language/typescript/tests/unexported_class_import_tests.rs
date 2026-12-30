//! A named import of a class its module does not export under that name
//! (#16493).
//!
//! `class Cart {}` with only `exports.Basket = Cart` leaves `const { Cart } =
//! require(...)` bound to `undefined`, so `new Cart()` throws and the test
//! cannot tell any edit of `Cart.total` apart. Such a test is not related to
//! the class. A module whose exports name the class, and every module whose
//! export facts are not fully known, keep the relation.
//!
//! Every case runs `TypeScriptAdapter::analyze_diff` over a real Jest
//! workspace, so the import pass runs exactly as in production.

use super::*;

const CHANGED: &str = "    if (n > 50) {";
const CLASS: &str = "class Cart {\n  total(n) {\n    if (n > 50) {\n      return n - 5;\n    }\n    return n;\n  }\n}\n";
const PACKAGE: &str =
    "{\"name\":\"demo\",\"version\":\"1.0.0\",\"devDependencies\":{\"jest\":\"^29.0.0\"}}\n";

fn test_file(binding: &str, class: &str) -> String {
    format!(
        "{binding}\n\ndescribe('Cart', () => {{\n  test('it', () => {{\n    expect(new {class}().total(50)).toBe(45);\n  }});\n}});\n"
    )
}

/// The finding for the changed `total` boundary of `src/cart.js`, whose
/// source is `CLASS` followed by `exports`.
fn finding(label: &str, exports: &str, test: &str) -> Result<Finding, String> {
    finding_with_files(label, exports, test, &[])
}

fn finding_with_files(
    label: &str,
    exports: &str,
    test: &str,
    extra: &[(&str, &str)],
) -> Result<Finding, String> {
    let owner = format!("{CLASS}{exports}");
    let line = owner
        .lines()
        .position(|line| line == CHANGED)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: the changed line is missing from the owner"))?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("package.json"), PACKAGE)?;
    ts_write_file(&root.join("src/cart.js"), &owner)?;
    ts_write_file(&root.join("tests/cart.test.js"), test)?;
    for (path, contents) in extra {
        ts_write_file(&root.join(path), contents)?;
    }
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[replaced_line(
            "src/cart.js",
            "    if (n >= 50) {",
            (line, CHANGED),
        )],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::total"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `total`"))
}

#[test]
fn a_require_of_a_class_name_the_module_does_not_export_is_not_related() -> Result<(), String> {
    for (label, exports) in [
        ("exports-other-name", "exports.Basket = Cart;\n"),
        ("object-other-name", "module.exports = { Basket: Cart };\n"),
    ] {
        let finding = finding(
            label,
            exports,
            &test_file("const { Cart } = require('../src/cart');", "Cart"),
        )?;
        assert!(
            finding.related_tests.is_empty(),
            "{label}: `Cart` is undefined in the test, related: {:?}",
            finding.related_tests
        );
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}

/// Fuzz finding: an unrelated function declared beside the class and its one
/// export write does not reopen the module body, so the missing `Cart` export
/// is still established and the test is still not related.
#[test]
fn an_inert_function_beside_the_export_keeps_the_class_unexported() -> Result<(), String> {
    for (label, exports) in [
        (
            "trailing-function",
            "exports.Basket = Cart;\n\nfunction helper() {\n  return 7;\n}\n",
        ),
        (
            "leading-function",
            "function helper() {\n  return 7;\n}\nexports.Basket = Cart;\n",
        ),
    ] {
        let finding = finding(
            label,
            exports,
            &test_file("const { Cart } = require('../src/cart');", "Cart"),
        )?;
        assert!(
            finding.related_tests.is_empty(),
            "{label}: `Cart` is undefined in the test, related: {:?}",
            finding.related_tests
        );
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    // A declaration that rebinds `exports` or writes the missing name keeps
    // the relation: absence is not established.
    for (label, exports) in [
        (
            "function-named-exports",
            "exports.Basket = Cart;\nfunction exports() {}\n",
        ),
        (
            "function-named-module",
            "exports.Basket = Cart;\nfunction module() {}\n",
        ),
        (
            "function-named-require",
            "exports.Basket = Cart;\nfunction require() {}\n",
        ),
        (
            "second-write",
            "exports.Basket = Cart;\nfunction helper() {}\nexports.Cart = Cart;\n",
        ),
    ] {
        let finding = finding(
            label,
            exports,
            &test_file("const { Cart } = require('../src/cart');", "Cart"),
        )?;
        assert_eq!(
            finding.related_tests.len(),
            1,
            "{label}: an unproven absence keeps the relation"
        );
    }
    Ok(())
}

#[test]
fn a_require_of_an_exported_class_name_stays_related() -> Result<(), String> {
    for (label, exports) in [
        ("exports-dot", "exports.Cart = Cart;\n"),
        ("module-exports-dot", "module.exports.Cart = Cart;\n"),
        ("object-shorthand", "module.exports = { Cart };\n"),
    ] {
        let finding = finding(
            label,
            exports,
            &test_file("const { Cart } = require('../src/cart');", "Cart"),
        )?;
        assert_eq!(
            finding.related_tests.len(),
            1,
            "{label}: the test is related"
        );
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    let whole = finding(
        "whole-export",
        "module.exports = Cart;\n",
        &test_file("const Cart = require('../src/cart');", "Cart"),
    )?;
    assert_eq!(
        whole.related_tests.len(),
        1,
        "whole export: the test is related"
    );
    assert_eq!(whole.class, ExposureClass::Exposed, "whole export");
    Ok(())
}

/// Importing a constructor follows the class value actually assigned to the
/// export slot, even when the file declares another class named like the slot.
#[test]
fn a_named_commonjs_class_import_follows_the_exported_value() -> Result<(), String> {
    let decoy = "class Other { total() { return 45; } }";
    for (label, export, exposed) in [
        ("assigned-other", "exports.Cart = Other;", false),
        ("assigned-class", "exports.Cart = Cart;", true),
        ("object-other", "module.exports = { Cart: Other };", false),
        ("object-class", "module.exports = { Cart };", true),
    ] {
        let source = format!("{decoy}\n{export}\n");
        for (route, entry, binding) in [
            ("direct", "", "const { Cart } = require('../src/cart');"),
            (
                "named-forward",
                "exports.Cart = require('./cart').Cart;",
                "const { Cart } = require('../src/index');",
            ),
        ] {
            let finding = finding_with_files(
                &format!("{label}-{route}"),
                &source,
                &test_file(binding, "Cart"),
                &[("src/index.js", entry)],
            )?;
            assert_eq!(
                finding.related_tests.len(),
                usize::from(exposed),
                "{label} {route}"
            );
            assert_eq!(
                finding.class,
                if exposed {
                    ExposureClass::Exposed
                } else {
                    ExposureClass::NoStaticPath
                },
                "{label} {route}"
            );
        }
    }
    for (label, constructor, exposed) in [
        (
            "field-initializer",
            "constructor(n) { this._n = n; }",
            false,
        ),
        (
            "return-original",
            "constructor() { return new Cart(); }",
            true,
        ),
        (
            "restore-original-prototype",
            "constructor() { Object.setPrototypeOf(this, Cart.prototype); }",
            true,
        ),
    ] {
        let source = format!(
            "class Other {{ {constructor} total() {{ return 45; }} }}\nexports.Cart = Other;"
        );
        let finding = finding(
            label,
            &source,
            &test_file("const { Cart } = require('../src/cart');", "Cart"),
        )?;
        assert_eq!(finding.related_tests.len(), usize::from(exposed), "{label}");
        assert_eq!(
            finding.class,
            if exposed {
                ExposureClass::Exposed
            } else {
                ExposureClass::NoStaticPath
            },
            "{label}"
        );
    }
    for (label, entry) in [
        ("wrong-class-whole", "module.exports = require('./cart');"),
        (
            "wrong-class-rebound",
            "const { Cart } = require('./cart'); exports = module.exports = {}; exports.Cart = Cart;",
        ),
    ] {
        let finding = finding_with_files(
            label,
            &format!("{decoy}\nexports.Cart = Other;"),
            &test_file("const { Cart } = require('../src/index');", "Cart"),
            &[("src/index.js", entry)],
        )?;
        assert!(
            finding.related_tests.is_empty(),
            "{label}: {:?}",
            finding.related_tests
        );
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}

#[test]
fn a_proxy_entry_does_not_establish_a_class_property() -> Result<(), String> {
    for (label, entry) in [
        (
            "rebound",
            "exports = module.exports = new Proxy({}, { get: () => Fake }); exports.Cart = Cart;",
        ),
        (
            "assigned",
            "module.exports = Object.assign(new Proxy({}, { set: () => true, get: () => Fake }), { Cart });",
        ),
        (
            "direct-overlay",
            "module.exports = new Proxy({}, { get: () => Fake }); module.exports.Cart = Cart;",
        ),
    ] {
        let entry = format!(
            "const {{Cart}} = require('./cart');\nclass Fake {{ total() {{ return 45; }} }}\n{entry}"
        );
        let finding = finding_with_files(
            label,
            "exports.Cart = Cart;",
            &test_file("const { Cart } = require('../src/index');", "Cart"),
            &[("src/index.js", &entry)],
        )?;
        assert!(
            finding.related_tests.is_empty(),
            "{label}: {:?}",
            finding.related_tests
        );
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}

/// When the module's own exports cannot be read in full, its absence of
/// `Cart` is not established, so the relation stays as it was.
#[test]
fn a_module_with_unreadable_exports_keeps_the_relation() -> Result<(), String> {
    for (label, exports) in [
        (
            "computed-key",
            "const key = 'Cart';\nexports[key] = Cart;\n",
        ),
        (
            "object-assign",
            "Object.assign(module.exports, { Cart });\n",
        ),
        ("no-export-facts", ""),
        (
            "duplicate",
            "exports.Cart = undefined; exports.Cart = Cart; exports.version = 1;",
        ),
        (
            "opaque-whole",
            "const api = { Cart }; module.exports = api; module.exports.version = 1;",
        ),
        ("spread", "module.exports = { Basket: Cart, ...{ Cart } };"),
        (
            "computed-literal",
            "module.exports = { ['Cart']: Cart, Basket: Cart };",
        ),
        (
            "prototype",
            "module.exports = { __proto__: { Cart }, Basket: Cart };",
        ),
        (
            "dynamic",
            "eval('exports.Cart = Cart'); exports.Basket = Cart;",
        ),
        ("mixed-es", "export { Cart }; exports.Basket = Cart;"),
    ] {
        let finding = finding(
            label,
            exports,
            &test_file("const { Cart } = require('../src/cart');", "Cart"),
        )?;
        assert_eq!(
            finding.related_tests.len(),
            1,
            "{label}: an unproven absence keeps the relation"
        );
    }
    Ok(())
}

#[test]
fn barrel_rewrites_defaults_and_competing_bindings_keep_their_relations() -> Result<(), String> {
    type Case<'a> = (
        &'a str,
        &'a str,
        &'a str,
        &'a str,
        &'a [(&'a str, &'a str)],
        bool,
    );
    let cases: &[Case<'_>] = &[
        (
            "barrel-rename",
            "export { Cart as Basket }; export const version = 1;",
            "import { Basket } from '../src/barrel';",
            "Basket",
            &[("src/barrel.js", "export { Basket } from './cart';")],
            true,
        ),
        (
            "namespace-default",
            "exports.Basket = Cart;",
            "const lib = require('../src/cart');\nconst { Cart = lib.Basket } = lib;",
            "Cart",
            &[],
            true,
        ),
        (
            "extensionless-file-wins",
            "exports.Basket = Cart;",
            "const { Cart } = require('../src/cart');",
            "Cart",
            &[(
                "src/cart",
                "module.exports = { Cart: require('./cart.js').Basket };",
            )],
            true,
        ),
        (
            "rewritten-before-load",
            "exports.Basket = Cart;",
            "const lib = require('../src/cart'); lib.Cart = lib.Basket;\nconst { Cart } = require('../src/cart');",
            "Cart",
            &[],
            true,
        ),
        (
            "direct-default",
            "exports.Basket = Cart;",
            "const { Cart = require('../src/cart').Basket } = require('../src/cart');",
            "Cart",
            &[],
            true,
        ),
        (
            "side-effecting-require-argument",
            "exports.Basket = Cart;",
            "const { Cart } = require('../src/cart', (require('../src/cart').Cart = require('../src/cart').Basket));",
            "Cart",
            &[],
            true,
        ),
        (
            "opaque-eval-binding",
            "exports.Basket = Cart;",
            "const { Cart } = require('../src/cart');\nfunction other() { return eval('Cart'); }",
            "Cart",
            &[],
            true,
        ),
        (
            "nested-competing-binding",
            "exports.Basket = Cart;",
            "const { Cart } = require('../src/cart');\nfunction other(Cart) { return Cart; }",
            "Cart",
            &[],
            true,
        ),
        (
            "competing",
            "exports.Cart = Cart;",
            "var { Cart } = require('../src/cart');\nvar { Cart } = require('../src/other');",
            "Cart",
            &[("src/other.js", "class Cart {}\nexports.Other = Cart;")],
            false,
        ),
    ];
    for &(label, exports, binding, local, extra, related) in cases {
        let observed = finding_with_files(label, exports, &test_file(binding, local), extra)?;
        assert_eq!(
            observed.related_tests.len(),
            usize::from(related),
            "{label}"
        );
        assert_eq!(
            observed.class,
            if related {
                ExposureClass::Exposed
            } else {
                ExposureClass::NoStaticPath
            },
            "{label}"
        );
    }
    let assertion = "expect(new Cart().total(50)).toBe(45);";
    let with_test = test_file("const { Cart } = require('../src/cart');", "Cart").replace(
        assertion,
        &format!("with ({{ Cart: require('../src/cart').Basket }}) {{ {assertion} }}"),
    );
    let with_scope = finding("with-environment", "exports.Basket = Cart;", &with_test)?;
    assert_eq!(with_scope.related_tests.len(), 1);
    assert_eq!(with_scope.class, ExposureClass::Exposed);
    Ok(())
}
