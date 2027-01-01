use super::{ChangedMembers, LOADS_RESOLVED, loaded_writes, module_facts};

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

fn static_writes(source: &str) -> Vec<String> {
    module_facts("src/plugin.ts", source)
        .static_writes
        .into_iter()
        .map(|write| format!("{}.{}", write.holder, write.member))
        .collect()
}

#[test]
fn a_static_write_keeps_the_exported_name_it_was_made_on() {
    let cases = [
        (
            "import { Cart as C } from './cart';\nC.total = () => 1;\n",
            "Cart.total",
        ),
        (
            "import * as lib from './lib';\n(lib.Cart as any).total = () => 1;\n",
            "Cart.total",
        ),
        (
            "import Cart from './cart';\nCart['total'] = () => 1;\n",
            "*Cart.total",
        ),
        (
            "const C = require('./cart').Cart;\nObject.assign(C, { total: () => 1 });\n",
            "Cart.total",
        ),
        (
            "async function f() {\n  const { Cart: C } = await import('./cart');\n  Reflect.set(C, 'total', () => 1);\n}\n",
            "Cart.total",
        ),
        (
            "import { Cart } from './cart';\nvi.spyOn(Cart, 'total').mockReturnValue(1);\n",
            "Cart.total",
        ),
        (
            "async function f() {\n  (await import('./cart')).Cart.total = () => 1;\n}\n",
            "Cart.total",
        ),
        (
            "import { Cart } from './cart';\nObject.defineProperties(Cart, { total: { value: 1 } });\n",
            "Cart.total",
        ),
        (
            "import { Cart } from './cart';\nReflect.set(Cart, `total`, () => 1);\n",
            "Cart.total",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(static_writes(source), [expected], "{source}");
        assert!(writes(source).is_empty(), "{source}");
    }
    // A read and a local object replace nothing. A computed key, or the object
    // handed to a call, may replace any member.
    assert_eq!(
        static_writes(
            "import { Cart } from './cart';\nconst local = { total: 1 };\nlocal.total = Cart.total;\nCart[local.total] = 1;\nObject.assign({}, Cart);\n'a'.replace(Cart, 'total');\n"
        ),
        ["Cart.*"]
    );
    assert!(
        static_writes(
            "import { Cart } from './cart';\nimport api from './api';\nconst local = { total: 1 };\nlocal.total = Cart.total;\napi.run(local.total);\n"
        )
        .is_empty()
    );
}

#[test]
fn loads_keep_relative_literal_specifiers_at_any_depth() {
    let facts = module_facts(
        "tests/a.test.ts",
        "import a from './a';\nimport type { T } from './types';\nimport 'vitest';\nexport * from '../b';\nfunction f(name: string) {\n  require('./c');\n  require(name);\n  return import('./d');\n}\n",
    );
    assert_eq!(facts.loads, ["./a", "../b", "./c", "./d"]);
}

#[test]
fn a_module_many_tests_load_is_resolved_once() {
    use std::collections::HashMap;
    let mut sources = HashMap::from([
        (
            "src/cart.js".to_string(),
            "exports.Cart = class {};\n".to_string(),
        ),
        (
            "src/plugin.js".to_string(),
            "const { Cart } = require('./cart');\nCart.prototype.first = () => 1;\n".to_string(),
        ),
    ]);
    let tests: Vec<String> = (0..10)
        .map(|index| format!("test/t{index}.test.js"))
        .collect();
    for test in &tests {
        sources.insert(test.clone(), "require('../src/plugin');\n".to_string());
    }
    let sources: HashMap<String, &String> = sources
        .iter()
        .map(|(file, source)| (file.clone(), source))
        .collect();
    let (mut facts, mut entries) = (HashMap::new(), HashMap::new());
    LOADS_RESOLVED.with(|count| count.set(0));
    for test in &tests {
        let written = loaded_writes(
            &sources,
            &mut facts,
            &mut entries,
            test,
            Vec::new(),
            &ChangedMembers::default(),
        );
        assert_eq!(written.into_iter().collect::<Vec<_>>(), ["first"]);
    }
    // Ten test files, the plugin and the class module: once each.
    assert_eq!(LOADS_RESOLVED.with(std::cell::Cell::get), tests.len() + 2);
}
