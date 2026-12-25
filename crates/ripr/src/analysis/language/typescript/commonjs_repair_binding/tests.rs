#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

const OWNER: &str = "function discount(amount) { return amount > 100 ? amount - 10 : amount; }\n";

fn exports(rest: &str) -> bool {
    module_exports_binding(
        Path::new("src/price.js"),
        &format!("{OWNER}{rest}"),
        "discount",
    )
}

fn requires(source: &str) -> bool {
    test_requires_binding(Path::new("test/price.test.js"), source, "discount")
}

#[test]
fn a_plain_commonjs_export_of_the_same_binding_is_proved() {
    for accepted in [
        "module.exports = { discount };",
        "module.exports = { other: 1, discount: discount };",
        "module.exports = { 'discount': discount, tax(x) { return this.rate * x; } };",
        "exports.discount = discount;",
        "module.exports.discount = discount;\nexports.tax = 2;",
    ] {
        assert!(exports(accepted), "{accepted}");
    }
}

#[test]
fn any_other_export_write_is_refused() {
    for refused in [
        "",
        "module.exports = discount;",
        "module.exports = { discount: tax };",
        "module.exports = { discount: (x) => x };",
        "module.exports = { get discount() { return tax; } };",
        "module.exports = { discount() { return 1; } };",
        "module.exports = { ...base, discount };",
        "module.exports = { discount, ...base };",
        "module.exports = { ['discount']: discount };",
        "module.exports = { discount, discount: tax };",
        "module.exports = { __proto__: base, discount };",
        "module.exports = build({ discount });",
        "module.exports = Object.freeze({ discount });",
        // Reassigned, or written twice.
        "module.exports = { discount };\nmodule.exports = { discount };",
        "module.exports = { discount };\nmodule.exports.discount = wrap(discount);",
        "exports.discount = discount;\nmodule.exports = { tax };",
        "exports.discount = discount;\nexports.discount = tax;",
        // Written where this reading does not follow control flow.
        "if (flag) { module.exports = { discount }; }",
        "module.exports = { discount };\nfunction swap() { module.exports.discount = tax; }",
        "module.exports = { discount };\nObject.assign(module.exports, extra);",
        "exports.discount = discount;\nconst out = exports; out.discount = tax;",
        "exports.discount = discount;\nthis.discount = tax;",
        "exports.discount = discount;\n(() => { this.discount = tax; })();",
        "exports.discount = discount;\narguments[0].discount = tax;",
        // The names are not the module's own.
        "const module = {}; module.exports = { discount };",
        "function f(exports) {}\nexports.discount = discount;",
        // ES syntax in the same file.
        "import x from './x.js';\nmodule.exports = { discount };",
        "export const y = 1;\nmodule.exports = { discount };",
    ] {
        assert!(!exports(refused), "{refused}");
    }
}

#[test]
fn only_a_top_level_const_destructure_of_a_relative_require_binds() {
    for accepted in [
        "const { discount } = require('../src/price');",
        "const { tax, discount: discount } = require(\"./price\");",
        "const p = require('path');\nconst { discount } = require('../src/price');\nrequire.resolve('../src/price');",
    ] {
        assert!(requires(accepted), "{accepted}");
    }
    for refused in [
        "let { discount } = require('../src/price');",
        "var { discount } = require('../src/price');",
        "const { tax: discount } = require('../src/price');",
        "const { discount = tax } = require('../src/price');",
        "const { discount } = require('price');",
        "const { discount } = require(target);",
        "const { discount } = require(`../src/price`);",
        "const { discount } = wrap(require('../src/price'));",
        "test('x', () => { const { discount } = require('../src/price'); });",
        "beforeEach(() => { ({ discount } = require('../src/price')); });",
        "const require = load;\nconst { discount } = require('../src/price');",
        "function f(require) {}\nconst { discount } = require('../src/price');",
        "require.cache[require.resolve('../src/price')] = fake;\nconst { discount } = require('../src/price');",
        "require = load;\nconst { discount } = require('../src/price');",
        "patch(require);\nconst { discount } = require('../src/price');",
    ] {
        assert!(!requires(refused), "{refused}");
    }
}

#[test]
fn a_refused_require_is_still_named_as_the_cause() {
    let named = |source: &str| {
        test_mentions_required_binding(Path::new("test/price.test.js"), source, "discount")
    };
    assert!(named(
        "beforeEach(() => { const { discount } = require('../src/price'); });"
    ));
    for refused in [
        "let { discount } = require('../src/price');",
        "beforeEach(() => { ({ discount } = require('../src/price')); });",
        "beforeEach(() => { ({ discount: d } = require('../src/price')); });",
        "const { discount: d } = require('../src/price');",
        "const { discount } = require(['..', 'src', 'price'].join('/'));",
    ] {
        assert!(named(refused), "{refused}");
    }
    assert!(!named("import { discount } from '../src/price.js';"));
    assert!(!named("const { tax } = require('../src/price');"));
}
