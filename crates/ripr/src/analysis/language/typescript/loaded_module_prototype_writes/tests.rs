use super::module_facts;

fn writes(source: &str) -> Vec<String> {
    module_facts("src/plugin.ts", source)
        .prototype_writes
        .into_iter()
        .collect()
}

#[test]
fn writes_are_counted_on_imported_prototypes_only() {
    assert_eq!(
        writes("import { Cart } from './cart';\nCart.prototype.first = () => 1;\n"),
        ["first"]
    );
    assert_eq!(
        writes("const lib = require('./lib');\nlib.Cart.prototype['total'] = () => 1;\n"),
        ["total"]
    );
    // A `require` binding declared inside a function is imported too.
    assert_eq!(
        writes(
            "function install() {\n  const { Cart } = require('./cart');\n  Cart.prototype.first = () => 1;\n}\ninstall();\n"
        ),
        ["first"]
    );
    assert_eq!(
        writes(
            "function install() {\n  const Cart = require('./cart').Cart;\n  Cart.prototype.last = () => 1;\n}\n"
        ),
        ["last"]
    );
    // The write may come before the declaration in source order.
    assert_eq!(
        writes(
            "function patch() {\n  Cart.prototype.first = () => 1;\n}\nfunction install() {\n  var { Cart } = require('./cart');\n  patch();\n}\n"
        ),
        ["first"]
    );
    assert_eq!(
        writes(
            "function install() {\n  Cart.prototype.last = () => 1;\n  var Cart = require('./cart').Cart;\n}\n"
        ),
        ["last"]
    );
    // A constructor the file declares is the owner-side rule's subject.
    assert!(
        writes("import './cart';\nfunction Cart() {}\nCart.prototype.first = () => 1;\n")
            .is_empty()
    );
    // A read, a static member and a computed key name no prototype member.
    assert!(
        writes(
            "import { Cart } from './cart';\nconst f = Cart.prototype.first;\nCart.first = f;\nCart.prototype[f.name] = f;\n"
        )
        .is_empty()
    );
}

#[test]
fn shaped_yarn_distribution_bundle_still_reports_prototype_writes() {
    let mut source = String::from(
        "var proto=Object.prototype;var loader=typeof require;\n\
         const packages = [\"@yarnpkg/a\",\"@yarnpkg/b\",\"@yarnpkg/c\",\"@yarnpkg/d\",\
         \"@yarnpkg/e\",\"@yarnpkg/f\",\"@yarnpkg/g\",\"@yarnpkg/h\"];\n\
         const { Cart } = require('../../src/cart');\n\
         Cart.prototype.first = function patchedFirst() { return 'a'; };\n",
    );
    assert_eq!(
        writes_with_file(".yarn/plugins/patch.cjs", &source),
        ["first"],
        "unpadded shaped bundle"
    );
    while source.len() < 250_000 {
        source.push_str("/* pad */\n");
    }
    while source.len() > 250_000 {
        source.pop();
    }
    let facts = module_facts(".yarn/plugins/patch.cjs", &source);
    assert_eq!(
        facts.prototype_writes.iter().cloned().collect::<Vec<_>>(),
        ["first"],
        "padded shaped bundle (loads={:?})",
        facts.loads
    );
}

fn writes_with_file(file: &str, source: &str) -> Vec<String> {
    module_facts(file, source)
        .prototype_writes
        .into_iter()
        .collect()
}

#[test]
fn loads_keep_relative_literal_specifiers_at_any_depth() {
    let facts = module_facts(
        "tests/a.test.ts",
        "import a from './a';\nimport type { T } from './types';\nimport 'vitest';\nexport * from '../b';\nfunction f(name: string) {\n  require('./c');\n  require(name);\n  return import('./d');\n}\n",
    );
    assert_eq!(facts.loads, ["./a", "../b", "./c", "./d"]);
}
