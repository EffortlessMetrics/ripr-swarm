//! Members an imported helper replaces on the object a test hands it (#23001).
//! A replaced `total` answers with the helper's value, whatever the changed line
//! does.

use super::*;

const CART: &str = "export class Cart {\n  n = 0;\n  add(k: number) {\n    this.n += k;\n  }\n  total() {\n    return this.n * 2;\n  }\n}\n";
const CHANGED: &str = "    return this.n * 2;";

/// The class of the change with `helper` in `test/patch.ts`, imported by
/// `import`, and `body` between the construction and the assertion.
fn class_of(label: &str, helper: &str, import: &str, body: &str) -> Result<ExposureClass, String> {
    let test = format!(
        "import {{ expect, it }} from 'vitest';\nimport {{ Cart }} from '../src/cart';\n{import}\nit('totals', () => {{\n  const cart = new Cart();\n{body}  cart.add(1);\n  expect(cart.total()).toBe(2);\n}});\n"
    );
    let line = CART
        .lines()
        .position(|text| text == CHANGED)
        .ok_or("changed line missing")?
        + 1;
    let root = ts_unique_tempdir(&label.replace(' ', "-"))?;
    for (file, text) in [
        ("src/cart.ts", CART),
        ("test/patch.ts", helper),
        ("test/index.ts", "export * from './patch';\n"),
        ("test/cart.test.ts", &test),
    ] {
        ts_write_file(&root.join(file), text)?;
    }
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/cart.ts", &[(line, CHANGED)])],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: no finding"))
}

#[test]
fn an_imported_helper_that_replaces_the_method_withholds_the_credit() -> Result<(), String> {
    for (label, helper, import, body) in [
        (
            "assign",
            "export function patch(c: any) {\n  c.total = () => 2;\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "cast",
            "import type { Cart } from '../src/cart';\nexport function patch(c: Cart) {\n  (c as any).total = () => 2;\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "arrow",
            "export const patch = (c: any) => {\n  c.total = () => 2;\n};\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "arrow expr",
            "export const patch = (c: any) => (c.total = () => 2);\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "key",
            "export function patch(c: any) {\n  c['total'] = () => 2;\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "Object.assign",
            "export function patch(c: any) {\n  Object.assign(c, { total: () => 2 });\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "defineProperty",
            "export function patch(c: any) {\n  Object.defineProperty(c, 'total', { value: () => 2 });\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "spyOn mocked",
            "import { vi } from 'vitest';\nexport function patch(c: any) {\n  vi.spyOn(c, 'total').mockReturnValue(2);\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "spyOn returned",
            "import { vi } from 'vitest';\nexport function patch(c: any) {\n  return vi.spyOn(c, 'total');\n}\n",
            "import { patch } from './patch';",
            "  patch(cart).mockReturnValue(2);\n",
        ),
        (
            "default",
            "export default function patch(c: any) {\n  c.total = () => 2;\n}\n",
            "import patch from './patch';",
            "  patch(cart);\n",
        ),
        (
            "namespace",
            "export function patch(c: any) {\n  c.total = () => 2;\n}\n",
            "import * as p from './patch';",
            "  p.patch(cart);\n",
        ),
        (
            "barrel",
            "export function patch(c: any) {\n  c.total = () => 2;\n}\n",
            "import { patch } from './index';",
            "  patch(cart);\n",
        ),
        (
            "renamed",
            "function doIt(c: any) {\n  c.total = () => 2;\n}\nexport { doIt as patch };\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "forwarded",
            "function inner(x: any) {\n  x.total = () => 2;\n}\nexport function patch(c: any) {\n  inner(c);\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "passed object",
            "export function patch(c: any, o: any) {\n  Object.assign(c, o);\n}\n",
            "import { patch } from './patch';",
            "  patch(cart, { total: () => 2 });\n",
        ),
        (
            "require",
            "module.exports = { patch };\nfunction patch(c: any) {\n  c.total = () => 2;\n}\n",
            "const helpers = require('./patch');",
            "  helpers.patch(cart);\n",
        ),
        (
            "class handed",
            "export function patch(c: any) {\n  c.prototype.total = () => 2;\n}\n",
            "import { patch } from './patch';",
            "  patch(Cart);\n",
        ),
        (
            "key handed",
            "export function patch(c: any, k: string, f: any) {\n  c[k] = f;\n}\n",
            "import { patch } from './patch';",
            "  patch(cart, 'total', () => 2);\n",
        ),
    ] {
        let class = class_of(label, helper, import, body)?;
        assert_ne!(class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn an_imported_helper_that_leaves_the_method_keeps_the_credit() -> Result<(), String> {
    for (label, helper, import, body) in [
        (
            "reads",
            "export function patch(c: any) {\n  c.add(0);\n  return c.total();\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "field",
            "export function patch(c: any) {\n  c.n = 0;\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "other fn",
            "export function other(c: any) {\n  c.total = () => 2;\n}\nexport function patch(c: any) {\n  c.add(0);\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "not called",
            "export function patch(c: any) {\n  c.total = () => 2;\n}\nexport const x = 1;\n",
            "import { x } from './patch';",
            "  void x;\n",
        ),
        (
            "own object",
            "export function patch(c: any) {\n  const o: any = {};\n  o.total = c.total();\n  return o;\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "compares",
            "export function patch(c: any) {\n  return c.total === undefined;\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "options",
            "export function patch(o: any, p: any) {\n  return Object.assign(o, p);\n}\n",
            "import { patch } from './patch';",
            "  const o = { a: 1 };\n  patch(o, JSON.parse(\"{}\"));\n",
        ),
        (
            "spy only",
            "import { vi } from 'vitest';\nexport function patch(c: any) {\n  vi.spyOn(c, 'total');\n}\n",
            "import { patch } from './patch';",
            "  patch(cart);\n",
        ),
        (
            "fields assign",
            "export function patch(c: any, o: any) {\n  Object.assign(c, o);\n}\n",
            "import { patch } from './patch';",
            "  patch(cart, { n: 0 });\n",
        ),
    ] {
        let class = class_of(label, helper, import, body)?;
        assert_eq!(class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}
