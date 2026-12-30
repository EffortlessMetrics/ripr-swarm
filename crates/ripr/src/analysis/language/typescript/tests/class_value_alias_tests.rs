//! A class published under another export name through a value alias
//! (`class BoxImpl {}; export const Box = BoxImpl;`): a test importing `Box`
//! constructs `BoxImpl`, so it relates to `BoxImpl`'s members exactly as a
//! test importing an exported `BoxImpl` does. `export const of = BoxImpl.of;`
//! is the static factory itself. A `let` alias, a call or conditional
//! initializer, another class's alias, a rebound, shadowed or mocked name and
//! a same-named export of another module stay unrelated.
//!
//! Every case runs `TypeScriptAdapter::analyze_diff` over a real workspace
//! and compares against the plain `export class BoxImpl` row.

use super::*;

const CHANGED: &str = "    return this.v * 3;";

const CLASS: &str = "class BoxImpl {\n  constructor(readonly v: number) {}\n  static of(v: number): BoxImpl {\n    return new BoxImpl(v);\n  }\n  double(): number {\n    return this.v * 3;\n  }\n}\n";

const BUILD: &str = "  const b = new Box(2);\n  expect(b.double()).toBe(4);";
const MAKE: &str = "  const b = make(2);\n  expect(b.double()).toBe(4);";

fn test_file(imports: &str, body: &str) -> String {
    format!(
        "import {{ expect, test, vi }} from 'vitest';\n{imports}\ntest('double', () => {{\n{body}\n}});\n"
    )
}

fn finding(label: &str, exports: &str, test: &str) -> Result<Finding, String> {
    let source = format!("{CLASS}{exports}\n");
    let line = source
        .lines()
        .position(|line| line == CHANGED)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: the changed line is missing"))?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/box.ts"), &source)?;
    ts_write_file(
        &root.join("src/other.ts"),
        "export class Box {\n  constructor(readonly v: number) {}\n  double(): number {\n    return 4;\n  }\n}\n",
    )?;
    ts_write_file(&root.join("test/box.test.ts"), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/box.ts", &[(line, CHANGED)])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

#[test]
fn an_aliased_class_export_relates_like_a_plain_class_export() -> Result<(), String> {
    let plain = finding(
        "cva-plain",
        "export { BoxImpl };",
        &test_file("import { BoxImpl as Box } from '../src/box';", BUILD),
    )?;
    assert_eq!(
        plain.related_tests.len(),
        1,
        "the baseline reaches the owner"
    );
    let named = "import { Box } from '../src/box';";
    let default = "import Box from '../src/box';";
    for (label, exports, imports, body) in [
        ("cva-const", "export const Box = BoxImpl;", named, BUILD),
        (
            "cva-asserted",
            "export const Box: typeof BoxImpl = BoxImpl as typeof BoxImpl;",
            named,
            BUILD,
        ),
        ("cva-export-as", "export { BoxImpl as Box };", named, BUILD),
        (
            "cva-listed-const",
            "const Box = BoxImpl;\nexport { Box };",
            named,
            BUILD,
        ),
        (
            "cva-default-const",
            "export const Box = BoxImpl;\nexport default Box;",
            default,
            BUILD,
        ),
        (
            "cva-default-listed",
            "const Box = BoxImpl;\nexport { Box as default };",
            default,
            BUILD,
        ),
        (
            "cva-renamed-import",
            "export const Box = BoxImpl;",
            "import { Box as Crate } from '../src/box';",
            "  const b = new Crate(2);\n  expect(b.double()).toBe(4);",
        ),
        (
            "cva-static-through-alias",
            "export const Box = BoxImpl;",
            named,
            "  const b = Box.of(2);\n  expect(b.double()).toBe(4);",
        ),
        (
            "cva-static-factory-alias",
            "export const make = BoxImpl.of;",
            "import { make } from '../src/box';",
            MAKE,
        ),
        (
            "cva-static-factory-listed",
            "const make = BoxImpl.of;\nexport { make };",
            "import { make } from '../src/box';",
            MAKE,
        ),
        (
            "cva-static-factory-default",
            "const make = BoxImpl.of;\nexport default make;",
            "import make from '../src/box';",
            MAKE,
        ),
    ] {
        let found = finding(label, exports, &test_file(imports, body))?;
        assert_eq!(found.related_tests.len(), 1, "{label}: {found:?}");
        assert_eq!(found.class, plain.class, "{label}");
    }
    Ok(())
}

/// The alias lends reach only: a weak assertion stays weak.
#[test]
fn an_aliased_class_export_does_not_strengthen_a_weak_assertion() -> Result<(), String> {
    let found = finding(
        "cva-weak",
        "export const Box = BoxImpl;",
        &test_file(
            "import { Box } from '../src/box';",
            "  const b = new Box(2);\n  expect(b.double()).toBeDefined();",
        ),
    )?;
    assert_eq!(found.related_tests.len(), 1);
    assert_eq!(found.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_name_that_may_not_hold_the_class_stays_unrelated() -> Result<(), String> {
    let named = "import { Box } from '../src/box';";
    let alias = "export const Box = BoxImpl;";
    let shadowed_const = format!(
        "  const Box = class {{ constructor(v: number) {{}} double() {{ return 4; }} }};\n{BUILD}"
    );
    let shadowed_class =
        format!("  class Box {{ constructor(v: number) {{}} double() {{ return 4; }} }}\n{BUILD}");
    let mocked = "import { Box } from '../src/box';\nvi.mock('../src/box');";
    let spied = format!("  vi.spyOn(Box.prototype, 'double').mockReturnValue(4);\n{BUILD}");
    let patched = format!("  Box.prototype.double = () => 4;\n{BUILD}");
    for (label, exports, imports, body) in [
        (
            "cva-let-reassigned",
            "export let Box = BoxImpl;\nBox = class {} as any;",
            named,
            BUILD,
        ),
        ("cva-let", "export let Box = BoxImpl;", named, BUILD),
        (
            "cva-default-let",
            "let Box = BoxImpl;\nexport default Box;",
            "import Box from '../src/box';",
            BUILD,
        ),
        (
            "cva-call",
            "const pick = () => BoxImpl;\nexport const Box = pick();",
            named,
            BUILD,
        ),
        (
            "cva-conditional",
            "export const Box = process.env.X ? BoxImpl : null;",
            named,
            BUILD,
        ),
        (
            "cva-other-class",
            "class Other {\n  constructor(v: number) {}\n  double() { return 4; }\n}\nexport const Box = Other;\nexport const Impl = BoxImpl;",
            named,
            BUILD,
        ),
        (
            "cva-rebound-alias",
            "export const Box = BoxImpl;\nBoxImpl = null as any;",
            named,
            BUILD,
        ),
        (
            "cva-rebound-rename",
            "export { BoxImpl as Box };\nBoxImpl = null as any;",
            named,
            BUILD,
        ),
        (
            "cva-other-module",
            alias,
            "import { Box } from '../src/other';",
            BUILD,
        ),
        ("cva-shadow-const", alias, named, shadowed_const.as_str()),
        ("cva-shadow-class", alias, named, shadowed_class.as_str()),
        ("cva-mocked", alias, mocked, BUILD),
        ("cva-type-alias", "export type Box = BoxImpl;", named, BUILD),
        (
            "cva-type-export-list",
            "export type { BoxImpl as Box };",
            named,
            BUILD,
        ),
        (
            "cva-type-specifier",
            "export { type BoxImpl as Box };",
            named,
            BUILD,
        ),
        (
            "cva-alias-of-alias",
            "const Mid = BoxImpl;\nexport const Box = Mid;",
            named,
            BUILD,
        ),
        (
            "cva-subclass",
            "class Sub extends BoxImpl {\n  double() { return 4; }\n}\nexport const Box = Sub;",
            named,
            BUILD,
        ),
        (
            "cva-module-patched-through-alias",
            "export const Box = BoxImpl;\nBox.prototype.double = () => 4;",
            named,
            BUILD,
        ),
        ("cva-spied", alias, named, spied.as_str()),
        ("cva-patched", alias, named, patched.as_str()),
        (
            "cva-static-factory-let",
            "export let make = BoxImpl.of;",
            "import { make } from '../src/box';",
            MAKE,
        ),
        (
            "cva-static-factory-replaced",
            "BoxImpl.of = (() => null) as any;\nexport const make = BoxImpl.of;",
            "import { make } from '../src/box';",
            MAKE,
        ),
        (
            "cva-static-of-another-class",
            "class Other {\n  static of(v: number) { return new Other(); }\n  double() { return 4; }\n}\nexport const make = Other.of;",
            "import { make } from '../src/box';",
            MAKE,
        ),
    ] {
        let found = finding(label, exports, &test_file(imports, body))?;
        assert!(
            found.related_tests.is_empty(),
            "{label}: no path is established, related: {:?}",
            found.related_tests
        );
        assert_eq!(found.class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}

/// A listed or default alias of a function resolves through a re-export barrel.
#[test]
fn a_listed_or_default_function_alias_resolves_through_a_barrel() -> Result<(), String> {
    for (label, exports, barrel) in [
        (
            "cva-fn-listed",
            "const pub = impl;\nexport { pub };",
            "export * from './m';\n",
        ),
        (
            "cva-fn-default",
            "const pub = impl;\nexport default pub;",
            "export { default as pub } from './m';\n",
        ),
    ] {
        let root = ts_unique_tempdir(label)?;
        ts_write_file(
            &root.join("src/m.ts"),
            &format!("function impl(v: number) {{\n  return v * 3;\n}}\n{exports}\n"),
        )?;
        ts_write_file(&root.join("src/index.ts"), barrel)?;
        ts_write_file(
            &root.join("test/m.test.ts"),
            &test_file("import { pub } from '../src';", "  expect(pub(2)).toBe(6);"),
        )?;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[changed_with_lines("src/m.ts", &[(2, "  return v * 3;")])],
        )?;
        let _ = std::fs::remove_dir_all(&root);
        let found = result
            .findings
            .first()
            .ok_or_else(|| format!("{label}: expected a finding"))?;
        assert_eq!(found.related_tests.len(), 1, "{label}: {found:?}");
    }
    Ok(())
}
