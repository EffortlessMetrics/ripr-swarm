//! A class or factory the test body destructures hides the import (#20127).
#![cfg(feature = "lang-typescript")]

use std::{error::Error, fs, process::Command};

const CLASS: &str = r#"export class Cart {
  size = 2;
  constructor(size = 2) { this.size = size * 1; }
  items(count: number): number[] { return [count * 3]; }
  get total(): number { return this.size * 3; }
}
export function makeCart(): Cart {
  return new Cart();
}
"#;
/// The class a test body binds instead: it answers every assertion below.
const FAKE: &str = "class { size = 6; total = 6; items() { return [6]; } }";
/// The import clause, its local, the assertion, and the changed line of `CLASS`.
const SHAPES: [(&str, &str, &str, usize); 6] = [
    (
        "{ Cart }",
        "Cart",
        "expect(new Cart().items(2)).toEqual([6]);",
        4,
    ),
    (
        "{ Cart }",
        "Cart",
        "const cart = new Cart();\n  expect(cart.items(2)).toEqual([6]);",
        4,
    ),
    (
        "{ Cart as Basket }",
        "Basket",
        "expect(new Basket().items(2)).toEqual([6]);",
        4,
    ),
    (
        "* as shop",
        "shop",
        "expect(new shop.Cart().items(2)).toEqual([6]);",
        4,
    ),
    ("{ Cart }", "Cart", "expect(new Cart().total).toBe(6);", 5),
    ("{ Cart }", "Cart", "expect(new Cart(6).size).toBe(6);", 3),
];

/// More ways to load the owner's module, written after the pattern.
const OWNER_LOADS: [&str; 12] = [
    " = await vi.importActual('../src/cart');",
    " = await vi.importActual<typeof import('../src/cart')>('../src/cart');",
    " = await vitest.importActual('../src/cart') as any;",
    " = jest.requireActual('../src/cart');",
    " = jest.requireActual<typeof import('../src/cart')>('../src/cart')",
    " = await import(`../src/cart`);",
    " = (await import('../src/cart'));",
    " = (await import('../src/cart')) as any;",
    " = (await vi.importActual('../src/cart') as unknown as Shop<number>);",
    " = require('../src/cart') as typeof import('../src/cart');",
    " = await import(/* webpackIgnore: true */ '../src/cart'); // real",
    ": typeof import('../src/cart') = await import('../src/cart');",
];

/// The related test count of the one finding on `line` of `src/cart.ts`.
fn related(class: &str, import: &str, body: &str, line: usize) -> Result<u64, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    fs::write(root.join("src/cart.ts"), class)?;
    fs::write(
        root.join("test/cart.test.ts"),
        format!(
            "import {{ expect, it }} from 'vitest';\n{import}\n\nit('counts', async () => {{\n  {body}\n}});\n"
        ),
    )?;
    let new = class.lines().nth(line - 1).ok_or("changed line")?;
    let old = new.replace("* 3", "* 2").replace("* 1", "* 4");
    assert_ne!(old, new);
    fs::write(
        root.join("change.diff"),
        format!(
            "diff --git a/src/cart.ts b/src/cart.ts\n--- a/src/cart.ts\n+++ b/src/cart.ts\n@@ -{line} +{line} @@\n-{old}\n+{new}\n"
        ),
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        // The scratch directory sits under the workspace `target/`, so name
        // the root instead of letting the upward lookup select this repository.
        .args(["check", "--root", ".", "--diff", "change.diff"])
        .args(["--format", "json"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let findings = report["findings"].as_array().ok_or("findings")?;
    assert_eq!(findings.len(), 1, "{body}");
    let total = findings[0]["related_tests_total"].as_u64().ok_or("total")?;
    let class = &findings[0]["classification"];
    assert_eq!(class == "no_static_path", total == 0, "{class} {body}");
    Ok(total)
}

fn import_of(clause: &str) -> String {
    format!("import {clause} from '../src/cart';")
}

#[test]
fn a_destructured_class_does_not_reach_the_import() -> Result<(), Box<dyn Error>> {
    for (clause, name, body, line) in SHAPES {
        let import = import_of(clause);
        assert_eq!(related(CLASS, &import, body, line)?, 1, "control: {body}");
        let fake = if name == "shop" {
            format!("{{ Cart: {FAKE} }}")
        } else {
            FAKE.to_owned()
        };
        for pattern in [
            format!("const {{ {name} }} = {{ {name}: {fake} }};"),
            format!("const {{ other: {name} }} = {{ other: {fake} }};"),
            format!("let [{name}] = [{fake}];"),
            format!("const o = {{ {name}: {fake} }}, {{ {name} }} = o;"),
            format!("const {{\n    {name} = {fake},\n  }} = {{}};"),
        ] {
            let body = format!("{pattern}\n  {body}");
            assert_eq!(related(CLASS, &import, &body, line)?, 0, "{body}");
        }
    }
    // A default export, and a factory that builds the instance.
    let default = CLASS.replace("export class", "export default class");
    let body = "expect(new Cart().items(2)).toEqual([6]);";
    let shadow = format!("const {{ Cart }} = {{ Cart: {FAKE} }};\n  {body}");
    assert_eq!(related(&default, &import_of("Cart"), body, 4)?, 1);
    assert_eq!(related(&default, &import_of("Cart"), &shadow, 4)?, 0);
    let body = "const cart = makeCart();\n  expect(cart.items(2)).toEqual([6]);";
    let shadow = format!("const {{ makeCart }} = {{ makeCart: () => new ({FAKE})() }};\n  {body}");
    assert_eq!(related(CLASS, &import_of("{ makeCart }"), body, 4)?, 1);
    assert_eq!(related(CLASS, &import_of("{ makeCart }"), &shadow, 4)?, 0);
    Ok(())
}

/// A key or a default value does not bind the name, and a literal load of the
/// owner's module binds the same class again.
#[test]
fn a_pattern_that_does_not_rebind_the_class_keeps_the_relation() -> Result<(), Box<dyn Error>> {
    for (clause, name, body, line) in SHAPES {
        let import = import_of(clause);
        let mut kept = vec![
            format!("const {{ {name}: other }} = {{ {name}: 1 }};"),
            format!("const {{ other = {name} }} = {{}};"),
        ];
        if name != "shop" {
            let pick = if name == "Cart" {
                "Cart"
            } else {
                "Cart: Basket"
            };
            kept.extend([
                format!("const {{ {pick} }} = await import('../src/cart');"),
                format!("const {{ {pick} }} = require('../src/cart');"),
                // A comment with a multi-byte character ahead of the load.
                format!("// d\u{e9}j\u{e0}\n  const {{\n    {pick},\n  }} = await import(\n    '../src/cart',\n  );"),
            ]);
            kept.extend(OWNER_LOADS.map(|load| format!("const {{ {pick} }}{load}")));
        }
        for pattern in kept {
            let body = format!("{pattern}\n  {body}");
            assert_eq!(related(CLASS, &import, &body, line)?, 1, "{body}");
        }
    }
    let default = CLASS.replace("export class", "export default class");
    let body = "const { default: Cart } = await import('../src/cart');\n  expect(new Cart().items(2)).toEqual([6]);";
    assert_eq!(related(&default, &import_of("Cart"), body, 4)?, 1);
    Ok(())
}

#[test]
fn a_load_of_another_module_is_a_shadow() -> Result<(), Box<dyn Error>> {
    let body = "expect(new Cart().items(2)).toEqual([6]);";
    for load in [
        "const { Cart } = await import('../src/other');".to_owned(),
        "const { Other: Cart } = await import('../src/cart');".to_owned(),
        format!(
            "const {{ Cart }} = await import('../src/cart')\n    .then(() => ({{ Cart: {FAKE} }}));"
        ),
        format!("const {{ Cart }} = await import('../src/cart') && {{ Cart: {FAKE} }};"),
        "const { Cart } = await vi.importActual('../src/other');".to_owned(),
        "const { Cart } = jest.requireActual<typeof import('../src/cart')>('../src/other');"
            .to_owned(),
        "const { Cart } = await import(`../src/${name}`);".to_owned(),
        "const { Cart } = await vi.importMock('../src/cart');".to_owned(),
        "const { Cart } = jest.requireMock('../src/cart');".to_owned(),
        // Without `await` the pattern reads a promise, not the module.
        "const { Cart } = vi.importActual('../src/cart');".to_owned(),
        format!("const {{ Cart }} = (await import('../src/cart') as any) && {{ Cart: {FAKE} }};"),
        format!(
            "const {{ Cart }} = await import('../src/cart') // real\n    .then(() => ({{ Cart: {FAKE} }}));"
        ),
    ] {
        let body = format!("{load}\n  {body}");
        assert_eq!(
            related(CLASS, &import_of("{ Cart }"), &body, 4)?,
            0,
            "{body}"
        );
    }
    Ok(())
}
