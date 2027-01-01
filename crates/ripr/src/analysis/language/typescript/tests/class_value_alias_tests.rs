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
    finding_with(label, exports, test, &[])
}

/// [`finding`] in a workspace that also holds `files`.
fn finding_with(
    label: &str,
    exports: &str,
    test: &str,
    files: &[(&str, &str)],
) -> Result<Finding, String> {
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
    for (file, text) in files {
        ts_write_file(&root.join(file), text)?;
    }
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

/// A write that replaces a member through `name`, in each spelling the
/// class-name patch scans do not read through an alias.
fn patches(name: &str) -> Vec<(&'static str, String)> {
    let fake = "(() => 4) as any";
    vec![
        ("assign", format!("{name}.of = {fake};")),
        ("cast", format!("({name} as any).of = {fake};")),
        ("non-null", format!("{name}!.prototype.double = {fake};")),
        (
            "satisfies",
            format!("({name} satisfies any as any).prototype.double = {fake};"),
        ),
        (
            "object-assign",
            format!("Object.assign({name}, {{ of: {fake} }});"),
        ),
        ("bracket", format!("({name} as any)['of'] = {fake};")),
        (
            "define-property",
            format!("Object.defineProperty({name}, 'of', {{ value: {fake} }});"),
        ),
        ("reflect", format!("Reflect.set({name}, 'of', {fake});")),
        (
            "prototype",
            format!("({name} as any).prototype.double = {fake};"),
        ),
        (
            "prototype-variable",
            format!("const P = {name}.prototype;\nP.double = {fake};"),
        ),
        (
            "destructured-prototype",
            format!("const {{ prototype }} = {name};\nprototype.double = {fake};"),
        ),
        (
            "instance-prototype",
            format!("Object.getPrototypeOf(new {name}(1)).double = {fake};"),
        ),
        (
            "spy-static",
            format!("vi.spyOn({name}, 'of').mockReturnValue({fake});"),
        ),
        (
            "spy-implementation",
            format!("vi.spyOn({name} as any, 'of').mockImplementation({fake});"),
        ),
        (
            "spy-once",
            format!("jest.spyOn({name}, 'of').mockReturnValueOnce({fake});"),
        ),
        (
            "spy-prototype",
            format!("vi.spyOn({name}.prototype, 'double').mockReturnValue(4);"),
        ),
        ("stub", format!("sinon.stub({name}, 'of').returns(4);")),
        ("replace", format!("sinon.replace({name}, 'of', {fake});")),
        ("mock-method", format!("mock.method({name}, 'of', {fake});")),
    ]
}

fn assert_unrelated(found: &Finding, label: &str) {
    assert!(
        found.related_tests.is_empty(),
        "{label}: no path is established, related: {:?}",
        found.related_tests
    );
    assert_ne!(found.class, ExposureClass::Exposed, "{label}");
}

#[test]
fn an_alias_a_module_may_patch_through_stays_unrelated() -> Result<(), String> {
    let named = test_file("import { Box } from '../src/box';", BUILD);
    let loaded = test_file(
        "import '../src/patch';\nimport { Box } from '../src/box';",
        BUILD,
    );
    let alias = "export const Box = BoxImpl;";
    for (spelling, patch) in patches("Box") {
        for (form, exports) in [
            ("const", format!("{alias}\n{patch}")),
            (
                "listed",
                format!("const Box = BoxImpl;\n{patch}\nexport {{ Box }};"),
            ),
        ] {
            let label = format!("cva-own-{form}-{spelling}");
            assert_unrelated(&finding(&label, &exports, &named)?, &label);
        }
        for (form, exports) in [
            ("const", alias),
            ("listed", "const Box = BoxImpl;\nexport { Box };"),
            ("rename", "export { BoxImpl as Box };"),
        ] {
            let label = format!("cva-third-{form}-{spelling}");
            let writer = format!("import {{ Box }} from './box';\n{patch}\n");
            let files = [("src/patch.ts", writer.as_str())];
            assert_unrelated(&finding_with(&label, exports, &loaded, &files)?, &label);
        }
    }
    Ok(())
}

#[test]
fn an_alias_that_leaves_through_another_module_stays_unrelated() -> Result<(), String> {
    let loaded = test_file(
        "import '../src/patch';\nimport { Box } from '../src/box';",
        BUILD,
    );
    let write = "(box as any).of = () => 4;";
    let barrel = ("src/index.ts", "export * from './box';\n");
    let cases: [(&str, String, &[(&str, &str)]); 11] = [
        (
            "namespace",
            "import * as m from './box';\n(m.Box as any).of = () => 4;\n".into(),
            &[],
        ),
        (
            "bare-namespace",
            "import * as box from './box';\nconst m: any = box;\nm.Box.of = () => 4;\n".into(),
            &[],
        ),
        (
            "namespace-re-export",
            format!("import {{ ns as box }} from './ns';\n(box.Box as any).of = () => 4;\n"),
            &[("src/ns.ts", "export * as ns from './box';\n")],
        ),
        (
            "barrel",
            format!("import {{ Box as box }} from './index';\n{write}\n"),
            &[barrel],
        ),
        (
            "renaming-barrel",
            format!("import {{ Crate as box }} from './index';\n{write}\n"),
            &[("src/index.ts", "export { Box as Crate } from './box';\n")],
        ),
        (
            "default-over-import",
            format!("import box from './index';\n{write}\n"),
            &[(
                "src/index.ts",
                "import { Box } from './box';\nexport default Box;\n",
            )],
        ),
        (
            "dynamic-import",
            "const m: any = await import('./box');\nm.Box.of = () => 4;\n".into(),
            &[],
        ),
        (
            "require",
            "const m = require('./box');\nm.Box.of = () => 4;\n".into(),
            &[],
        ),
        (
            "namespace-spy",
            "import { vi } from 'vitest';\nimport * as m from './box';\nvi.spyOn(m, 'Box').mockImplementation((() => 4) as any);\n".into(),
            &[],
        ),
        (
            "eval",
            "import { Box } from './box';\neval('Box.of = () => 4');\n".into(),
            &[],
        ),
        (
            "unresolved-path-alias",
            "import { Box } from '@/box';\n(Box as any).of = () => 4;\n".into(),
            &[],
        ),
    ];
    for (name, writer, extra) in &cases {
        let label = format!("cva-leaves-{name}");
        let mut files = vec![("src/patch.ts", writer.as_str())];
        files.extend_from_slice(extra);
        let found = finding_with(&label, "export const Box = BoxImpl;", &loaded, &files)?;
        assert_unrelated(&found, &label);
    }
    // A runner setup file sits in the test directory and registers no test.
    let found = finding_with(
        "cva-leaves-setup",
        "export const Box = BoxImpl;",
        &test_file("import { Box } from '../src/box';", BUILD),
        &[
            (
                "test/test-setup.ts",
                "import { Box } from '../src/box';\n(Box as any).of = () => 4;\n",
            ),
            (
                "vitest.config.ts",
                "export default { test: { setupFiles: ['./test/test-setup.ts'] } };\n",
            ),
        ],
    )?;
    assert_unrelated(&found, "cva-leaves-setup");
    let found = finding(
        "cva-own-eval",
        "export const Box = BoxImpl;\neval('Box.of = () => 4');",
        &test_file("import { Box } from '../src/box';", BUILD),
    )?;
    assert_unrelated(&found, "cva-own-eval");
    Ok(())
}

/// Reading, constructing, holding, passing and loading the alias replace no
/// member.
#[test]
fn ordinary_uses_of_an_alias_keep_its_reach() -> Result<(), String> {
    let loaded = test_file(
        "import '../src/use';\nimport { Box } from '../src/box';",
        BUILD,
    );
    for (label, user) in [
        (
            "cva-use-values",
            "import { Box } from './box';\nexport const b = new Box(1);\nexport const c = Box.of(1).double();\nexport const is = (x: unknown) => x instanceof Box;\nexport class Sub extends Box {}\n",
        ),
        (
            "cva-use-types",
            "import { Box } from './box';\nexport let b: Box | undefined;\nexport type T = typeof Box;\nexport interface I extends Box {}\n",
        ),
        (
            "cva-use-forward",
            "import { Box } from './box';\nexport { Box };\nexport * from './box';\n",
        ),
        (
            "cva-use-namespace",
            "import * as m from './box';\nexport const b = new m.Box(1);\nexport const all = [m, m.Box];\n",
        ),
        (
            "cva-use-holders",
            "import { Box } from './box';\nexport const registry = { box: Box };\nexport const providers = [Box];\n",
        ),
        (
            "cva-use-argument",
            "import { Box } from './box';\ndeclare function reg(c: unknown): void;\nexport const u = () => reg(Box);\n",
        ),
        (
            "cva-use-reads",
            "import { Box } from './box';\nexport const has = () => 'double' in Box.prototype;\nexport const n = () => [Box.name, new Box(1).constructor.name];\nexport const copy = Object.assign({}, Box.prototype);\n",
        ),
        (
            "cva-use-instance-write",
            "import { Box } from './box';\nconst b: any = new Box(1);\nb.tag = 1;\nObject.assign(new Box(2), { tag: 2 });\n",
        ),
        (
            "cva-use-lazy",
            "export const lazy = () => import('./box');\n",
        ),
        (
            "cva-use-not-a-replacement",
            "import { Box } from './box';\ndeclare const text: any;\ndeclare const api: any;\nexport const t = () => [text.replace(Box, 'x'), api.method(Box, 'of')];\n",
        ),
    ] {
        let found = finding_with(
            label,
            "export const Box = BoxImpl;",
            &loaded,
            &[("src/use.ts", user)],
        )?;
        assert_eq!(found.related_tests.len(), 1, "{label}: {found:?}");
    }
    // The class's own static counter is not a write through the alias.
    let found = finding(
        "cva-use-own-counter",
        "export const Box = BoxImpl;\n(BoxImpl as any).count = 0;",
        &test_file("import { Box } from '../src/box';", BUILD),
    )?;
    assert_eq!(found.related_tests.len(), 1, "{found:?}");
    Ok(())
}

/// A barrel import of an `export const` or renamed export resolved to the
/// class before the alias mapping existed; no use of the alias elsewhere may
/// take that reach away (#20687). A listed `const` alias gains it.
#[test]
fn a_barrel_import_keeps_its_reach_whatever_else_uses_the_alias() -> Result<(), String> {
    let test = test_file("import { Box } from '../src';", BUILD);
    let barrel = ("src/index.ts", "export * from './box';\n");
    let held = [
        "import { Box } from './box';\nexport const registry = { box: Box };\n",
        "import { Box } from './box';\nexport const providers = [Box];\n",
        "import { Box } from './box';\ndeclare function reg(c: unknown): void;\nexport const u = () => reg(Box);\n",
        "import { Box } from './box';\nexport const has = () => 'double' in Box.prototype;\n",
        "import { Box } from './box';\nexport const n = () => new Box(1).constructor.name;\n",
        "export const lazy = () => import('./box');\n",
    ];
    let written =
        "import { Box } from './box';\nexport const cfg = () => { (Box as any).debug = true; };\n";
    for (form, exports, adds_the_reach) in [
        ("const", "export const Box = BoxImpl;", false),
        ("rename", "export { BoxImpl as Box };", false),
        ("listed", "const Box = BoxImpl;\nexport { Box };", true),
    ] {
        for (index, user) in held.iter().enumerate() {
            let label = format!("cva-barrel-{form}-{index}");
            let found = finding_with(&label, exports, &test, &[barrel, ("src/use.ts", user)])?;
            assert_eq!(found.related_tests.len(), 1, "{label}: {found:?}");
            assert_eq!(found.class, ExposureClass::Exposed, "{label}");
        }
        let label = format!("cva-barrel-{form}-written");
        let found = finding_with(&label, exports, &test, &[barrel, ("src/use.ts", written)])?;
        assert_eq!(
            found.related_tests.len(),
            usize::from(!adds_the_reach),
            "{label}: {found:?}"
        );
    }
    Ok(())
}

/// The writes the narrowed rule names beyond the spellings above.
#[test]
fn a_write_through_a_second_name_of_an_alias_stays_unrelated() -> Result<(), String> {
    let loaded = test_file(
        "import '../src/patch';\nimport { Box } from '../src/box';",
        BUILD,
    );
    let import = "import { Box } from './box';\n";
    let fake = "(() => 4) as any";
    for (label, patch) in [
        (
            "cva-write-define-properties",
            format!("{import}Object.defineProperties(Box, {{ of: {{ value: {fake} }} }});"),
        ),
        (
            "cva-write-set-prototype",
            format!("{import}Object.setPrototypeOf(Box.prototype, {{}});"),
        ),
        (
            "cva-write-delete",
            format!("{import}delete (Box.prototype as any).double;"),
        ),
        (
            "cva-write-destructured-target",
            format!("{import}[(Box as any).of] = [{fake}];"),
        ),
        (
            "cva-write-second-name",
            format!("{import}let C: any;\nC = Box;\nC.of = {fake};"),
        ),
        (
            "cva-write-hoisted",
            format!(
                "{import}function patch() {{ P.double = {fake}; }}\nvar P: any = Box.prototype;\npatch();"
            ),
        ),
        (
            "cva-write-constructor",
            format!("{import}(new Box(1) as any)['constructor'].prototype.double = {fake};"),
        ),
        (
            "cva-write-destructured-constructor",
            format!(
                "{import}const {{ constructor: C }} = new Box(1) as any;\nC.prototype.double = {fake};"
            ),
        ),
        (
            "cva-write-bound-instance",
            format!("{import}const b = new Box(1);\nObject.getPrototypeOf(b).double = {fake};"),
        ),
        (
            "cva-write-loaded-destructured",
            format!(
                "const {{ Box }}: any = await import('./box');\nBox.prototype.double = {fake};"
            ),
        ),
        (
            "cva-write-then",
            format!("await import('./box').then(({{ Box }}: any) => {{ Box.of = {fake}; }});"),
        ),
    ] {
        let found = finding_with(
            label,
            "export const Box = BoxImpl;",
            &loaded,
            &[("src/patch.ts", patch.as_str())],
        )?;
        assert_unrelated(&found, label);
    }
    Ok(())
}

/// `export const make = BoxImpl.of` holds whatever `of` is by then.
#[test]
fn a_factory_alias_of_a_class_the_module_may_patch_stays_unrelated() -> Result<(), String> {
    let test = test_file("import { make } from '../src/box';", MAKE);
    let fake = "(() => null) as any";
    for (label, patch) in [
        (
            "cva-factory-second-name",
            format!("const C: any = BoxImpl;\nObject.assign(C, {{ of: {fake} }});"),
        ),
        (
            "cva-factory-bracket",
            format!("(BoxImpl as any)['of'] = {fake};"),
        ),
        (
            "cva-factory-computed",
            format!("(BoxImpl as any)['o' + 'f'] = {fake};"),
        ),
        (
            "cva-factory-reflect",
            format!("Reflect.set(BoxImpl, 'of', {fake});"),
        ),
        ("cva-factory-eval", "eval('BoxImpl.of = null');".to_string()),
    ] {
        let exports = format!("{patch}\nexport const make = BoxImpl.of;");
        assert_unrelated(&finding(label, &exports, &test)?, label);
    }
    Ok(())
}

/// The finding on `return v * 2;` in a workspace of `files`, whose first
/// entry is the changed source.
fn finding_on_twice(label: &str, files: &[(&str, &str)]) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    for (file, text) in files {
        ts_write_file(&root.join(file), text)?;
    }
    let (changed, source) = files.first().ok_or("no source")?;
    let (line, text) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.ends_with("return v * 2;"))
        .ok_or_else(|| format!("{label}: the changed line is missing"))?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(changed, &[(line + 1, text)])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line + 1)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

/// A spy on a static through the alias runs in place of the method, from a
/// third module, a setup file or the declaring module.
#[test]
fn a_spy_on_a_static_through_an_alias_stays_unrelated() -> Result<(), String> {
    let class = "class BoxImpl {\n  static twice(v: number): number {\n    return v * 2;\n  }\n}\n";
    let test = test_file(
        "import { Box } from '../src/box';",
        "  expect(Box.twice(2)).toBe(4);",
    );
    let loaded = format!("import '../src/patch';\n{test}");
    let spy = "vi.spyOn(Box, 'twice').mockReturnValue(4);";
    let patch = format!("import {{ vi }} from 'vitest';\nimport {{ Box }} from './box';\n{spy}\n");
    let setup =
        format!("import {{ vi }} from 'vitest';\nimport {{ Box }} from '../src/box';\n{spy}\n");
    let config = "export default { test: { setupFiles: ['./test/setup.ts'] } };\n";
    for (form, exports) in [
        ("const", "export const Box = BoxImpl;\n"),
        ("rename", "export { BoxImpl as Box };\n"),
        ("listed", "const Box = BoxImpl;\nexport { Box };\n"),
    ] {
        let source = format!("{class}{exports}");
        let label = format!("cva-spy-{form}");
        let found = finding_on_twice(
            &format!("{label}-control"),
            &[("src/box.ts", &source), ("test/box.test.ts", &test)],
        )?;
        assert_eq!(found.class, ExposureClass::Exposed, "{label}: {found:?}");
        let found = finding_on_twice(
            &format!("{label}-third"),
            &[
                ("src/box.ts", &source),
                ("src/patch.ts", &patch),
                ("test/box.test.ts", &loaded),
            ],
        )?;
        assert_unrelated(&found, &format!("{label}-third"));
        let found = finding_on_twice(
            &format!("{label}-setup"),
            &[
                ("src/box.ts", &source),
                ("test/setup.ts", &setup),
                ("vitest.config.ts", config),
                ("test/box.test.ts", &test),
            ],
        )?;
        assert_unrelated(&found, &format!("{label}-setup"));
        if form != "rename" {
            let own = format!("import {{ vi }} from 'vitest';\n{source}{spy}\n");
            let found = finding_on_twice(
                &format!("{label}-own"),
                &[("src/box.ts", &own), ("test/box.test.ts", &test)],
            )?;
            assert_unrelated(&found, &format!("{label}-own"));
        }
    }
    Ok(())
}

/// A listed or default alias of a function is not followed, so through a barrel
/// it reads as it did before: `static_unknown`, and `no_static_path` when the
/// test spies on the exported name.
#[test]
fn a_listed_or_default_function_alias_is_not_followed_through_a_barrel() -> Result<(), String> {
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
        let source = format!("function impl(v: number) {{\n  return v * 2;\n}}\n{exports}\n");
        for (spied, test) in [
            (
                false,
                test_file("import { pub } from '../src';", "  expect(pub(2)).toBe(4);"),
            ),
            (
                true,
                test_file(
                    "import { pub } from '../src';\nimport * as m from '../src';\nvi.spyOn(m, 'pub').mockReturnValue(4);",
                    "  expect(pub(2)).toBe(4);",
                ),
            ),
        ] {
            let label = format!("{label}-{spied}");
            let found = finding_on_twice(
                &label,
                &[
                    ("src/m.ts", &source),
                    ("src/index.ts", barrel),
                    ("test/m.test.ts", &test),
                ],
            )?;
            assert_unrelated(&found, &label);
            let before = if spied {
                ExposureClass::NoStaticPath
            } else {
                ExposureClass::StaticUnknown
            };
            assert_eq!(found.class, before, "{label}");
        }
    }
    Ok(())
}

const TWICE: &str =
    "class BoxImpl {\n  static twice(v: number): number {\n    return v * 2;\n  }\n}\n";
const TWICE_TEST: &str = "  expect(Box.twice(2)).toBe(4);";

/// A write through an import ripr cannot trace is judged by name, from a third
/// module or a setup file, as the loaded-module scan judges the plain class.
#[test]
fn a_patch_through_an_untraced_import_of_an_alias_stays_unrelated() -> Result<(), String> {
    let spy = "vi.spyOn(Box, 'twice').mockReturnValue(4);";
    let write = "(Box as any).twice = () => 4;";
    let config = "export default { test: { setupFiles: ['./test/setup.ts'] } };\n";
    for (form, exports) in [
        ("const", "export const Box = BoxImpl;\n"),
        ("rename", "export { BoxImpl as Box };\n"),
        ("listed", "const Box = BoxImpl;\nexport { Box };\n"),
        ("default", "const Box = BoxImpl;\nexport default Box;\n"),
    ] {
        let source = format!("{TWICE}{exports}");
        let default = form == "default";
        let import = |specifier: &str| {
            if default {
                format!("import Box from '{specifier}';\n")
            } else {
                format!("import {{ Box }} from '{specifier}';\n")
            }
        };
        let test = test_file(&import("../src/box"), TWICE_TEST);
        let loaded = format!("import '../src/patch';\n{test}");
        let barrel = if default {
            "export { default } from './box';\n"
        } else {
            "export * from './box';\n"
        };
        for (at, specifier) in [
            ("scoped", "@box"),
            ("tilde", "~box"),
            ("barrel", "@/lib"),
            ("stem", "@/shapes"),
            ("missing", "./generated/shapes"),
        ] {
            for (kind, patch) in [("spy", spy), ("write", write)] {
                let label = format!("cva-untraced-{form}-{at}-{kind}");
                let module = format!(
                    "import {{ vi }} from 'vitest';\n{}{patch}\n",
                    import(specifier)
                );
                let found = finding_on_twice(
                    &format!("{label}-third"),
                    &[
                        ("src/box.ts", &source),
                        ("src/lib.ts", barrel),
                        ("src/patch.ts", &module),
                        ("test/box.test.ts", &loaded),
                    ],
                )?;
                assert_unrelated(&found, &format!("{label}-third"));
                let found = finding_on_twice(
                    &format!("{label}-setup"),
                    &[
                        ("src/box.ts", &source),
                        ("src/lib.ts", barrel),
                        ("test/setup.ts", &module),
                        ("vitest.config.ts", config),
                        ("test/box.test.ts", &test),
                    ],
                )?;
                assert_unrelated(&found, &format!("{label}-setup"));
            }
            // Without the patch, and with a patch of an unrelated name.
            for (kind, module) in [
                (
                    "read",
                    format!("{}export const size = Box.name;\n", import(specifier)),
                ),
                (
                    "unrelated",
                    format!(
                        "import {{ vi }} from 'vitest';\nimport {{ Other }} from '{specifier}';\nvi.spyOn(Other, 'twice').mockReturnValue(4);\n"
                    ),
                ),
            ] {
                let label = format!("cva-untraced-{form}-{at}-{kind}");
                let found = finding_on_twice(
                    &label,
                    &[
                        ("src/box.ts", &source),
                        ("src/lib.ts", barrel),
                        ("src/patch.ts", &module),
                        ("test/box.test.ts", &loaded),
                    ],
                )?;
                assert_eq!(found.class, ExposureClass::Exposed, "{label}: {found:?}");
            }
        }
    }
    Ok(())
}

/// The name may be read off a namespace, renamed by the import, or reach the
/// module through a barrel over an untraced specifier.
#[test]
fn a_patch_through_an_untraced_name_in_another_position_stays_unrelated() -> Result<(), String> {
    let source = format!("{TWICE}export const Box = BoxImpl;\n");
    let test = test_file(
        "import '../src/patch';\nimport { Box } from '../src/box';",
        TWICE_TEST,
    );
    let barrel = "export * from '@box';\n";
    for (label, patch) in [
        (
            "cva-untraced-namespace",
            "import * as shapes from '@';\nshapes.Box.twice = () => 4;",
        ),
        (
            "cva-untraced-namespace-export",
            "import * as shapes from '@';\nvi.spyOn(shapes, 'Box');",
        ),
        (
            "cva-untraced-namespace-computed",
            "import * as shapes from '@';\n(shapes as any)[key].twice = () => 4;",
        ),
        (
            "cva-untraced-local-name",
            "import { Crate as Box } from '@';\nBox.twice = () => 4;",
        ),
        (
            "cva-untraced-default-member",
            "import shapes from '@';\nshapes.Box.twice = () => 4;",
        ),
        (
            "cva-untraced-loaded",
            "const { Box }: any = await import('@box');\nBox.twice = () => 4;",
        ),
        (
            "cva-untraced-relative-barrel",
            "import { Box } from './lib';\nBox.twice = () => 4;",
        ),
    ] {
        let found = finding_on_twice(
            label,
            &[
                ("src/box.ts", &source),
                ("src/lib.ts", barrel),
                ("src/patch.ts", patch),
                ("test/box.test.ts", &test),
            ],
        )?;
        assert_unrelated(&found, label);
    }
    // A name the resolved module declares itself is another value.
    let found = finding_on_twice(
        "cva-traced-elsewhere",
        &[
            ("src/box.ts", &source),
            (
                "src/other.ts",
                "export const Box = { twice: (v: number) => v };\n",
            ),
            (
                "src/patch.ts",
                "import { Box } from './other';\nBox.twice = () => 4;",
            ),
            ("test/box.test.ts", &test),
        ],
    )?;
    assert_eq!(found.class, ExposureClass::Exposed, "{found:?}");
    Ok(())
}

/// The in-file scans read a test file's own text, so a file that registers
/// tests and is loaded by another one is read as a module too.
#[test]
fn a_patch_in_a_loaded_file_that_registers_tests_stays_unrelated() -> Result<(), String> {
    let source = format!("{TWICE}export const Box = BoxImpl;\n");
    let import = "import { Box } from '../src/box';";
    for (label, file, specifier) in [
        ("cva-helper-suite", "test/shared.ts", "./shared"),
        ("cva-helper-spec", "test/other.test.ts", "./other.test"),
        (
            "cva-helper-aliased",
            "test/other.test.ts",
            "@suite/other.test",
        ),
        ("cva-helper-unimported", "test/setup.ts", ""),
    ] {
        let load = if specifier.is_empty() {
            String::new()
        } else {
            format!("import '{specifier}';\n")
        };
        let test = test_file(&format!("{load}{import}"), TWICE_TEST);
        for (kind, patch) in [
            ("spy", "vi.spyOn(Box, 'twice').mockReturnValue(4);"),
            ("write", "(Box as any).twice = () => 4;"),
            ("none", ""),
        ] {
            let label = format!("{label}-{kind}");
            let helper = format!(
                "import {{ it, vi }} from 'vitest';\n{import}\n{patch}\nit('s', () => {{}});\n"
            );
            let found = finding_on_twice(
                &label,
                &[
                    ("src/box.ts", &source),
                    (file, &helper),
                    ("test/box.test.ts", &test),
                ],
            )?;
            if patch.is_empty() {
                assert_eq!(found.class, ExposureClass::Exposed, "{label}: {found:?}");
            } else {
                assert_unrelated(&found, &label);
            }
        }
    }
    // A test file nothing loads patches its own run only.
    let test = test_file(import, TWICE_TEST);
    let other = format!(
        "import {{ it, vi }} from 'vitest';\n{import}\nit('s', () => {{ vi.spyOn(Box, 'twice').mockReturnValue(4); }});\n"
    );
    let found = finding_on_twice(
        "cva-helper-own-run",
        &[
            ("src/box.ts", &source),
            ("test/other.test.ts", &other),
            ("test/box.test.ts", &test),
        ],
    )?;
    assert_eq!(found.class, ExposureClass::Exposed, "{found:?}");
    Ok(())
}
