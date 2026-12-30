//! Method owners called on a receiver that is not a literal `new Owner()` of
//! the declaring class (#15924):
//!
//! - `const c = makeCart()`: an exported factory of the owner's module whose
//!   every return is `new Cart(...)`;
//! - `const c = Cart.make()`: a static factory of the owner's class;
//! - `const c = new SpecialCart()`: a class that inherits the method
//!   unchanged, in the owner's file or another module.
//!
//! Every case runs `TypeScriptAdapter::analyze_diff` over a real workspace.
//! A positive row must read as the `new Cart()` form of the same test does
//! (same relation, and the same class or `weakly_exposed` where only the
//! constructed form earns the exact boundary witness of #16482), so the new
//! receivers can lend nothing a constructed receiver does not. Every shape that could make the
//! receiver or the method something else must stay `no_static_path`.

use super::*;

const CHANGED: &str = "        if (amount > threshold) {";

fn class_source(name: &str, extra_members: &str) -> String {
    format!(
        "export class {name} {{\n    total = 0;\n    apply(amount: number, threshold: number): number {{\n        if (amount > threshold) {{\n            return amount - 10;\n        }}\n        return amount;\n    }}\n{extra_members}}}\n"
    )
}

/// `Cart` with a static factory, plus `tail` after the class.
fn cart(tail: &str) -> String {
    format!(
        "{}{tail}",
        class_source("Cart", "    static make(): Cart { return new Cart(); }\n")
    )
}

fn base_cart() -> String {
    class_source("BaseCart", "")
}

/// A vitest file with `imports`, file-level `setup` and one test that runs
/// `receiver` and then asserts `c.apply(100, 100)` is `100`.
fn test_file(imports: &str, setup: &str, receiver: &str) -> String {
    format!(
        "import {{ describe, it, expect, vi, beforeEach }} from 'vitest';\n{imports}\n{setup}\ndescribe('cart', () => {{\n  it('keeps amount at threshold', () => {{\n    {receiver}\n    expect(c.apply(100, 100)).toBe(100);\n  }});\n}});\n"
    )
}

/// One fixture row: label, workspace files, test file.
type OwnedRow<'a> = (&'a str, Vec<(&'a str, &'a str)>, String);

/// The finding for the changed `apply` boundary in `src/cart.ts`.
fn finding(label: &str, files: &[(&str, &str)], test: &str) -> Result<Finding, String> {
    finding_at(label, files, test, CHANGED)
}

/// The finding for the changed `changed` line of `apply` in `src/cart.ts`.
fn finding_at(
    label: &str,
    files: &[(&str, &str)],
    test: &str,
    changed: &str,
) -> Result<Finding, String> {
    finding_in(label, files, "test/c.test.ts", test, changed)
}

/// [`finding_at`] with the test written to `test_path` (e.g. a `.js` test).
fn finding_in(
    label: &str,
    files: &[(&str, &str)],
    test_path: &str,
    test: &str,
    changed: &str,
) -> Result<Finding, String> {
    let owner = files
        .iter()
        .find(|(path, _)| *path == "src/cart.ts")
        .map(|(_, source)| *source)
        .ok_or_else(|| format!("{label}: the fixture has no src/cart.ts"))?;
    let line = owner
        .lines()
        .position(|line| line == changed)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: the changed line is missing from the owner"))?;
    let root = ts_unique_tempdir(label)?;
    for (path, source) in files {
        ts_write_file(&root.join(path), source)?;
    }
    ts_write_file(&root.join(test_path), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/cart.ts", &[(line, changed)])],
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
                .is_some_and(|owner| owner.0.ends_with("::apply"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `apply`"))
}

/// What the test's `new <Class>()` form reads for the same change: the
/// class and the related tests' relation reasons.
type Reading = (ExposureClass, Vec<Option<crate::domain::RelationReason>>);

fn reading(finding: &Finding) -> Reading {
    (
        finding.class.clone(),
        finding
            .related_tests
            .iter()
            .map(|related| related.relation_reason)
            .collect(),
    )
}

/// The `new Cart()` reading every positive row must equal.
fn constructed_reading() -> Result<Reading, String> {
    let owner = cart("");
    let finding = finding(
        "recv-baseline",
        &[("src/cart.ts", &owner)],
        &test_file(
            "import { Cart } from '../src/cart';",
            "",
            "const c = new Cart();",
        ),
    )?;
    let reading = reading(&finding);
    assert_eq!(
        reading.1.len(),
        1,
        "baseline: the constructed receiver relates the test"
    );
    assert_ne!(reading.0, ExposureClass::NoStaticPath, "baseline");
    Ok(reading)
}

fn assert_reads_like_constructed(
    label: &str,
    files: &[(&str, &str)],
    test: &str,
) -> Result<(), String> {
    let expected = constructed_reading()?;
    let finding = finding(label, files, test)?;
    let actual = reading(&finding);
    assert_eq!(
        actual.1, expected.1,
        "{label}: same relation as `new Cart()`"
    );
    // The exact boundary witness reads a literal `new Cart()` receiver
    // (#16482), not a factory-built one, so a factory row may stay
    // `weakly_exposed` where `new Cart()` reads `exposed`. It never reads
    // stronger than the constructed form.
    let witness_only_gap =
        expected.0 == ExposureClass::Exposed && actual.0 == ExposureClass::WeaklyExposed;
    assert!(
        actual.0 == expected.0 || witness_only_gap,
        "{label}: read {:?}, `new Cart()` reads {:?}",
        actual.0,
        expected.0
    );
    Ok(())
}

fn assert_no_static_path(label: &str, files: &[(&str, &str)], test: &str) -> Result<(), String> {
    let finding = finding(label, files, test)?;
    assert!(
        finding.related_tests.is_empty(),
        "{label}: no path is established, related: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    Ok(())
}

// ── factories ───────────────────────────────────────────────────────────────

const FUNCTION_FACTORY: &str = "export function makeCart(): Cart { return new Cart(); }\n";

#[test]
fn exported_factory_receiver_reads_like_a_constructed_receiver() -> Result<(), String> {
    let rows = [
        (
            "recv-function-factory",
            FUNCTION_FACTORY,
            "import { makeCart } from '../src/cart';",
            "const c = makeCart();",
        ),
        (
            "recv-arrow-factory",
            "export const makeCart = (): Cart => new Cart();\n",
            "import { makeCart } from '../src/cart';",
            "const c = makeCart();",
        ),
        (
            "recv-renamed-factory-import",
            FUNCTION_FACTORY,
            "import { makeCart as build } from '../src/cart';",
            "const c = build();",
        ),
        (
            "recv-namespace-factory",
            FUNCTION_FACTORY,
            "import * as shop from '../src/cart';",
            "const c = shop.makeCart();",
        ),
    ];
    for (label, tail, imports, receiver) in rows {
        let owner = cart(tail);
        assert_reads_like_constructed(
            label,
            &[("src/cart.ts", &owner)],
            &test_file(imports, "", receiver),
        )?;
    }
    Ok(())
}

#[test]
fn static_factory_receiver_reads_like_a_constructed_receiver() -> Result<(), String> {
    let rows = [
        (
            "recv-static-factory",
            "import { Cart } from '../src/cart';",
            "const c = Cart.make();",
        ),
        (
            "recv-static-factory-alias",
            "import { Cart as Basket } from '../src/cart';",
            "const c = Basket.make();",
        ),
        (
            "recv-static-factory-namespace",
            "import * as shop from '../src/cart';",
            "const c = shop.Cart.make();",
        ),
    ];
    let owner = cart("");
    for (label, imports, receiver) in rows {
        assert_reads_like_constructed(
            label,
            &[("src/cart.ts", &owner)],
            &test_file(imports, "", receiver),
        )?;
    }
    Ok(())
}

#[test]
fn factory_that_may_return_something_else_stays_unreached() -> Result<(), String> {
    let rows = [
        (
            "recv-neg-factory-cached-return",
            "let cached: Cart | undefined;\nexport function makeCart(): Cart {\n  if (cached) { return cached; }\n  return new Cart();\n}\n",
        ),
        (
            "recv-neg-factory-async",
            "export async function makeCart(): Promise<Cart> { return new Cart(); }\n",
        ),
        (
            "recv-neg-factory-other-class",
            "class Other { apply(amount: number, threshold: number): number { return amount; } }\nexport function makeCart(): Other { return new Other(); }\n",
        ),
        (
            "recv-neg-factory-wrapped",
            "export function makeCart(): Cart { return wrap(new Cart()); }\nfunction wrap(cart: Cart): Cart { return { apply: () => 100 } as unknown as Cart; }\n",
        ),
        (
            "recv-neg-factory-reassigned",
            "export let makeCart = (): Cart => new Cart();\nmakeCart = () => ({ apply: () => 100 }) as unknown as Cart;\n",
        ),
    ];
    for (label, tail) in rows {
        let owner = cart(tail);
        assert_no_static_path(
            label,
            &[("src/cart.ts", &owner)],
            &test_file(
                "import { makeCart } from '../src/cart';",
                "",
                "const c = makeCart();",
            ),
        )?;
    }
    Ok(())
}

#[test]
fn static_member_that_is_not_a_sole_fresh_instance_factory_stays_unreached() -> Result<(), String> {
    let rows = [
        (
            "recv-neg-static-new-this",
            "    static make(): Cart { return new this(); }\n",
            "",
        ),
        (
            "recv-neg-static-cached",
            "    static shared = new Cart();\n    static make(): Cart { return Cart.shared; }\n",
            "",
        ),
        (
            "recv-neg-static-reassigned-in-owner",
            "    static make(): Cart { return new Cart(); }\n",
            "Cart.make = () => ({ apply: () => 100 }) as unknown as Cart;\n",
        ),
        (
            "recv-neg-static-index-written-in-owner",
            "    static make(): Cart { return new Cart(); }\n",
            "Cart['make'] = () => ({ apply: () => 100 }) as unknown as Cart;\n",
        ),
        (
            "recv-neg-static-spaced-index-written-in-owner",
            "    static make(): Cart { return new Cart(); }\n",
            "Cart ['make'] = () => ({ apply: () => 100 }) as unknown as Cart;\n",
        ),
        (
            "recv-neg-static-spaced-bulk-written-in-owner",
            "    static make(): Cart { return new Cart(); }\n",
            "Object.assign( Cart, { make: () => ({ apply: () => 100 }) });\n",
        ),
        (
            "recv-neg-static-async",
            "    static async make(): Promise<Cart> { return new Cart(); }\n",
            "",
        ),
    ];
    for (label, members, tail) in rows {
        let owner = format!("{}{tail}", class_source("Cart", members));
        assert_no_static_path(
            label,
            &[("src/cart.ts", &owner)],
            &test_file(
                "import { Cart } from '../src/cart';",
                "",
                "const c = Cart.make();",
            ),
        )?;
    }
    Ok(())
}

/// What the test file does can make the receiver, the factory or the method
/// something else; each withholds the factory reach.
#[test]
fn factory_receiver_the_test_can_replace_stays_unreached() -> Result<(), String> {
    let function_import = "import { makeCart } from '../src/cart';";
    let class_import = "import { Cart } from '../src/cart';";
    let rows = [
        (
            "recv-neg-test-shadows-factory",
            function_import,
            "",
            "const makeCart = () => ({ apply: (a: number, t: number) => a });\n    const c = makeCart();",
        ),
        (
            "recv-neg-test-reassigns-receiver",
            function_import,
            "",
            "let c = makeCart();\n    c = { apply: (a: number, t: number) => a } as any;",
        ),
        (
            "recv-neg-test-assigns-method",
            function_import,
            "",
            "const c = makeCart();\n    c.apply = () => 100;",
        ),
        (
            "recv-neg-test-spies-prototype",
            "import { Cart, makeCart } from '../src/cart';",
            "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply').mockReturnValue(100); });",
            "const c = makeCart();",
        ),
        (
            "recv-neg-test-mocks-owner-module",
            function_import,
            "vi.mock('../src/cart');",
            "const c = makeCart();",
        ),
        (
            "recv-neg-test-replaces-static",
            class_import,
            "beforeEach(() => { Cart.make = () => ({ apply: () => 100 }) as any; });",
            "const c = Cart.make();",
        ),
        (
            "recv-neg-test-spies-static",
            class_import,
            "beforeEach(() => { vi.spyOn(Cart, 'make').mockReturnValue({ apply: () => 100 } as any); });",
            "const c = Cart.make();",
        ),
        (
            "recv-neg-test-member-of-factory-result",
            function_import,
            "",
            "const c = makeCart().clone();",
        ),
    ];
    let owner = cart(FUNCTION_FACTORY);
    for (label, imports, setup, receiver) in rows {
        assert_no_static_path(
            label,
            &[("src/cart.ts", &owner)],
            &test_file(imports, setup, receiver),
        )?;
    }
    Ok(())
}

/// An exported factory reached through a re-export barrel (`import { ok }
/// from '../src'`) binds the very function the direct import binds, and an
/// overloaded factory's signatures are type-only (neverthrow `ok`/`Ok.map`,
/// 2026-12-09 Stryker calibration). Each reads as the `new Cart()` form does.
#[test]
fn barrel_and_overloaded_factory_receivers_read_like_a_constructed_receiver() -> Result<(), String>
{
    let overloaded = "export function makeCart(): Cart\nexport function makeCart(seed: number): Cart\nexport function makeCart(seed?: number): Cart {\n  return new Cart();\n}\n";
    let rows = [
        (
            "recv-barrel-named-factory",
            FUNCTION_FACTORY,
            "export { makeCart, Cart } from './cart';\n",
            "import { makeCart } from '../src';",
            "const c = makeCart();",
        ),
        (
            "recv-barrel-star-factory",
            FUNCTION_FACTORY,
            "export * from './cart';\n",
            "import { makeCart } from '../src/index';",
            "const c = makeCart();",
        ),
        (
            "recv-barrel-renamed-factory",
            FUNCTION_FACTORY,
            "export { makeCart as cart } from './cart';\n",
            "import { cart } from '../src';",
            "const c = cart();",
        ),
        (
            "recv-overloaded-factory",
            overloaded,
            "export * from './cart';\n",
            "import { makeCart } from '../src/cart';",
            "const c = makeCart(1);",
        ),
        (
            "recv-barrel-overloaded-factory",
            overloaded,
            "export * from './cart';\n",
            "import { makeCart } from '../src';",
            "const c = makeCart();",
        ),
    ];
    for (label, tail, barrel, imports, receiver) in rows {
        let owner = cart(tail);
        assert_reads_like_constructed(
            label,
            &[("src/cart.ts", &owner), ("src/index.ts", barrel)],
            &test_file(imports, "", receiver),
        )?;
    }
    Ok(())
}

/// The barrel hop and the overload rule lend nothing the direct import would
/// not: a mocked module on the chain, a barrel name bound to another
/// function, and an overloaded factory whose implementation may return
/// something else all stay unreached.
#[test]
fn barrel_or_overloaded_factory_that_may_not_build_the_class_stays_unreached() -> Result<(), String>
{
    let other =
        "export function makeOther(): Cart { return { apply: () => 100 } as unknown as Cart; }\n";
    let rows: [OwnedRow<'_>; 4] = [
        (
            "recv-neg-barrel-mocked-owner",
            vec![("src/index.ts", "export * from './cart';\n")],
            test_file(
                "import { makeCart } from '../src';",
                "vi.mock('../src/cart');",
                "const c = makeCart();",
            ),
        ),
        (
            "recv-neg-barrel-mocked-barrel",
            vec![("src/index.ts", "export * from './cart';\n")],
            test_file(
                "import { makeCart } from '../src';",
                "vi.mock('../src');",
                "const c = makeCart();",
            ),
        ),
        (
            "recv-neg-barrel-name-is-another-function",
            vec![
                ("src/other.ts", other),
                (
                    "src/index.ts",
                    "export { makeOther as makeCart } from './other';\n",
                ),
            ],
            test_file(
                "import { makeCart } from '../src';",
                "",
                "const c = makeCart();",
            ),
        ),
        (
            "recv-neg-barrel-unrelated-local-mock-api",
            vec![("src/index.ts", "export * from './cart';\n")],
            test_file(
                "import { makeCart, Cart } from '../src';\nimport { mock } from 'node:test';",
                "const mocked = 1;\nbeforeEach(() => { mock.method(Cart.prototype, 'apply', () => 100); });",
                "const c = makeCart();",
            ),
        ),
    ];
    let owner = cart(FUNCTION_FACTORY);
    for (label, mut files, test) in rows {
        files.push(("src/cart.ts", &owner));
        assert_no_static_path(label, &files, &test)?;
    }
    let cached = "let cached: Cart | undefined;\nexport function makeCart(): Cart\nexport function makeCart(seed: number): Cart\nexport function makeCart(seed?: number): Cart {\n  if (cached) { return cached; }\n  return new Cart();\n}\n";
    let owner = cart(cached);
    assert_no_static_path(
        "recv-neg-overloaded-factory-cached-return",
        &[("src/cart.ts", &owner)],
        &test_file(
            "import { makeCart } from '../src/cart';",
            "",
            "const c = makeCart();",
        ),
    )
}

/// The factory itself, as a changed function owner, still discloses the
/// barrel hop after the barrel rewrite follows its import (#18349).
#[test]
fn factory_owner_called_through_a_barrel_keeps_the_reexport_relation() -> Result<(), String> {
    for (label, imports, receiver) in [
        (
            "recv-factory-owner-barrel",
            "import { makeCart } from '../src';",
            "const c = makeCart();",
        ),
        (
            "recv-factory-owner-barrel-renamed",
            "import { makeCart as build } from '../src';",
            "const c = build();",
        ),
    ] {
        assert_eq!(
            factory_owner_reasons(label, imports, receiver)?,
            [Some(crate::domain::RelationReason::ReExportChainFollowed)],
            "{label}: the factory owner is reached through the barrel and says so"
        );
    }
    Ok(())
}

/// The relation reasons of the finding for a changed `makeCart` factory line,
/// with a `src/index.ts` star barrel and the given test imports.
fn factory_owner_reasons(
    label: &str,
    imports: &str,
    receiver: &str,
) -> Result<Vec<Option<crate::domain::RelationReason>>, String> {
    let changed = "export function makeCart(): Cart { return new Cart(); }";
    let owner = cart(FUNCTION_FACTORY);
    let line = owner
        .lines()
        .position(|line| line == changed)
        .map(|index| index + 1)
        .ok_or("the factory line is in the owner")?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/cart.ts"), &owner)?;
    ts_write_file(&root.join("src/index.ts"), "export * from './cart';\n")?;
    ts_write_file(
        &root.join("test/c.test.ts"),
        &test_file(imports, "", receiver),
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/cart.ts", &[(line, changed)])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    let finding = result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::makeCart"))
        })
        .ok_or(format!("{label}: expected a finding for `makeCart`"))?;
    Ok(finding
        .related_tests
        .iter()
        .map(|related| related.relation_reason)
        .collect())
}

/// A local `mock` that may still replace the method keeps refusing: an
/// imported `mock` API in a multi-line import list (aliased, so no `mock.` or
/// `mock(` follows the name), and a local installed with `Object.assign`.
#[test]
fn local_mock_that_may_replace_the_method_keeps_refusing() -> Result<(), String> {
    let rows = [
        (
            "recv-neg-multiline-imported-mock-alias",
            "import {\n  makeCart,\n} from '../src/cart';\nimport {\n  mock,\n} from 'node:test';",
            "const m = mock;\nfunction other() { const mock = 1; return mock; }",
            "const c = makeCart();\n    m.method(c, 'apply', () => 100);",
        ),
        (
            "recv-neg-local-mock-installed-by-assign",
            "import { makeCart } from '../src/cart';",
            "const mock = () => 100;",
            "const c = makeCart();\n    Object.assign(c, { apply: mock });",
        ),
    ];
    let owner = cart(FUNCTION_FACTORY);
    for (label, imports, setup, receiver) in rows {
        assert_no_static_path(
            label,
            &[("src/cart.ts", &owner)],
            &test_file(imports, setup, receiver),
        )?;
    }
    Ok(())
}

/// A test file that names a local value `mock` (`const mock =
/// td.object()`) or reads a mock function's record (`fn.mock.calls`)
/// replaces no member, so the factory receiver still relates; a `vi.mock`
/// call and an imported `mock` API keep refusing (see the rows above).
#[test]
fn local_mock_value_and_mock_state_reads_keep_the_factory_receiver() -> Result<(), String> {
    let rows = [
        (
            "recv-local-mock-value",
            "const mock = { name: 'stub' };\nconst other = [mock];",
        ),
        (
            "recv-mock-state-read",
            "const spy = vi.fn();\nconst seen = () => spy.mock.calls.length + spy.mock.results.length;",
        ),
    ];
    let owner = cart(FUNCTION_FACTORY);
    for (label, setup) in rows {
        assert_reads_like_constructed(
            label,
            &[("src/cart.ts", &owner)],
            &test_file(
                "import { makeCart } from '../src/cart';",
                setup,
                "const c = makeCart();",
            ),
        )?;
    }
    Ok(())
}

/// A nested `describe` whose test declares its own local with the receiver's
/// name (`const c = makeCart()` in a sibling block) binds nothing in the
/// outer test's scope, so the outer factory-built and constructed receivers
/// still relate (neverthrow `tests/index.test.ts`, where every `describe`
/// nests tests that each declare `const okVal = ok(12)`). A nested callback
/// that ASSIGNS an outer name still withholds.
#[test]
fn sibling_nested_test_locals_do_not_shadow_the_receiver() -> Result<(), String> {
    let owner = cart(FUNCTION_FACTORY);
    let nested = |receiver: &str, inner: &str| {
        format!(
            "import {{ describe, it, expect }} from 'vitest';\nimport {{ Cart, makeCart }} from '../src/cart';\n\ndescribe('cart', () => {{\n  it('keeps amount at threshold', () => {{\n    {receiver}\n    expect(c.apply(100, 100)).toBe(100);\n  }});\n\n  describe('inner', () => {{\n    it('other', () => {{\n      {inner}\n      expect(c.total).toBe(0);\n    }});\n  }});\n}});\n"
        )
    };
    for (label, receiver) in [
        ("recv-nested-sibling-local-factory", "const c = makeCart();"),
        ("recv-nested-sibling-local-new", "const c = new Cart();"),
    ] {
        assert_reads_like_constructed(
            label,
            &[("src/cart.ts", &owner)],
            &nested(receiver, "const c = makeCart();"),
        )?;
    }
    // The outer receiver lives in the describe scope, and a nested callback
    // reassigns it: the outer test may run on the replacement.
    let assigned = "import { describe, it, expect, beforeEach } from 'vitest';\nimport { Cart } from '../src/cart';\n\ndescribe('cart', () => {\n  let c = new Cart();\n  it('keeps amount at threshold', () => {\n    expect(c.apply(100, 100)).toBe(100);\n  });\n\n  describe('inner', () => {\n    beforeEach(() => {\n      [1].forEach(() => { c = { apply: () => 100 } as any; });\n    });\n    it('other', () => {\n      expect(c.total).toBe(0);\n    });\n  });\n});\n";
    // Control: without the nested write the describe-level receiver relates,
    // so the refusal below is the write's doing.
    let unassigned = assigned.replace("c = { apply: () => 100 } as any;", "void 0;");
    let control = finding(
        "recv-nested-describe-receiver-control",
        &[("src/cart.ts", &owner)],
        &unassigned,
    )?;
    assert!(
        !control.related_tests.is_empty(),
        "control: the describe-level `new Cart()` receiver relates"
    );
    assert_no_static_path(
        "recv-neg-nested-callback-assigns-outer-receiver",
        &[("src/cart.ts", &owner)],
        assigned,
    )?;
    // Other ways a nested callback can still write the outer receiver: a
    // default parameter value, a deeper callback, and `eval`.
    for (label, write) in [
        (
            "recv-neg-nested-default-parameter-write",
            "[1].forEach((x = (c = { apply: () => 100 } as any)) => x);",
        ),
        (
            "recv-neg-nested-deeper-callback-write",
            "[1].forEach(() => { [2].map(() => { c = { apply: () => 100 } as any; }); });",
        ),
        (
            "recv-neg-nested-eval-write",
            "[1].forEach(() => { eval('c = { apply: () => 100 }'); });",
        ),
    ] {
        let source = assigned.replace(
            "[1].forEach(() => { c = { apply: () => 100 } as any; });",
            write,
        );
        assert!(
            source.contains(write),
            "{label}: the write is in the fixture"
        );
        assert_no_static_path(label, &[("src/cart.ts", &owner)], &source)?;
    }
    Ok(())
}

// ── inline factory receivers (#18389) ──────────────────────────────────────

/// A generic factory shaped like ts-pattern's `match`: every return is a
/// fresh `Cart`, cast through `as any`.
const GENERIC_FACTORY: &str = "export function makeCart<const T, U = unknown>(seed?: T): Cart {\n  return new Cart() as any;\n}\n";

/// A vitest file with `imports`, file-level `setup` and one test whose whole
/// body is `body`.
fn inline_test_file(imports: &str, setup: &str, body: &str) -> String {
    format!(
        "import {{ describe, it, expect, vi, beforeEach }} from 'vitest';\n{imports}\n{setup}\ndescribe('cart', () => {{\n  it('keeps amount at threshold', () => {{\n    {body}\n  }});\n}});\n"
    )
}

/// What the variable form (`const c = makeCart(); expect(c.apply(...))`)
/// reads for the same change, through the given imports and factory.
fn factory_variable_reading(
    label: &str,
    files: &[(&str, &str)],
    imports: &str,
    receiver: &str,
) -> Result<Reading, String> {
    let finding = finding(label, files, &test_file(imports, "", receiver))?;
    let reading = reading(&finding);
    assert_eq!(
        reading.1.len(),
        1,
        "{label}: the factory-built local relates the test"
    );
    Ok(reading)
}

/// A method called directly on a factory call reads exactly as the variable
/// form of the same test does: same relation, same class (#18389). The local
/// is bound without type arguments, which the variable form does not read.
#[test]
fn inline_factory_call_receiver_reads_like_the_factory_built_local() -> Result<(), String> {
    let generic = cart(GENERIC_FACTORY);
    let plain = cart(FUNCTION_FACTORY);
    let barrel = "export * from './cart';\n";
    let named = "import { makeCart } from '../src/cart';";
    let rows: [(&str, &str, &str, &str, &str); 9] = [
        (
            "recv-inline-plain",
            &plain,
            named,
            "const c = makeCart();",
            "expect(makeCart().apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-generic-typed",
            &generic,
            named,
            "const c = makeCart(1);",
            "expect(makeCart<number>(1).apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-generic-object-type",
            &generic,
            named,
            "const c = makeCart({ a: '', b() {} } as any);",
            "expect(makeCart<{ a: string; b: () => void }, Array<number>>({ a: '', b() {} } as any).apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-multi-line",
            &generic,
            named,
            "const c = makeCart(1);",
            "const r = makeCart<number>(1)\n      // the next line continues the chain\n      .apply(100, 100);\n    expect(r).toBe(100);",
        ),
        (
            "recv-inline-optional-chain",
            &plain,
            named,
            "const c = makeCart();",
            "expect(makeCart()?.apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-renamed-import",
            &plain,
            "import { makeCart as build } from '../src/cart';",
            "const c = build();",
            "expect(build().apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-namespace-import",
            &plain,
            "import * as shop from '../src/cart';",
            "const c = shop.makeCart();",
            "expect(shop.makeCart().apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-barrel",
            &generic,
            "import { makeCart } from '../src';",
            "const c = makeCart(1);",
            "expect(\n      makeCart(1)\n        .apply(100, 100),\n    ).toBe(100);",
        ),
        (
            "recv-inline-static-factory",
            &plain,
            "import { Cart } from '../src/cart';",
            "const c = Cart.make();",
            "expect(Cart.make().apply(100, 100)).toBe(100);",
        ),
    ];
    for (label, owner, imports, receiver, body) in rows {
        let files = [("src/cart.ts", owner), ("src/index.ts", barrel)];
        let expected =
            factory_variable_reading(&format!("{label}-variable"), &files, imports, receiver)?;
        let actual = reading(&finding(
            label,
            &files,
            &inline_test_file(imports, "", body),
        )?);
        assert_eq!(
            actual, expected,
            "{label}: the inline call reads as the factory-built local does"
        );
    }
    Ok(())
}

/// An effect-family change (`this.items.push(...)`, the shape of ts-pattern's
/// `patterns.push(...)`) reads the same for the inline call as for the
/// factory-built local, whatever the assertion observes: the whole call, a
/// local bound to it, or a chain continued past it. The inline receiver
/// lends the effect guard nothing the local does not (#18389).
#[test]
fn inline_factory_call_effect_change_reads_like_the_factory_built_local() -> Result<(), String> {
    let changed = "            this.items.push(amount);";
    let owner = format!(
        "export class Cart {{\n    items: number[] = [];\n    apply(amount: number, threshold: number): number {{\n        if (amount > threshold) {{\n{changed}\n        }}\n        return this.items.length;\n    }}\n}}\n{FUNCTION_FACTORY}"
    );
    let files = [("src/cart.ts", owner.as_str())];
    let imports = "import { makeCart } from '../src/cart';";
    let rows = [
        (
            "recv-inline-effect-whole-call",
            "const c = makeCart();\n    expect(c.apply(100, 1)).toBe(1);",
            "expect(makeCart().apply(100, 1)).toBe(1);",
        ),
        (
            "recv-inline-effect-bound-result",
            "const c = makeCart();\n    const r = c.apply(100, 1);\n    expect(r).toBe(1);",
            "const r = makeCart().apply(100, 1);\n    expect(r).toBe(1);",
        ),
        (
            "recv-inline-effect-continued-chain",
            "const c = makeCart();\n    const r = c.apply(100, 1).toFixed();\n    expect(r).toBe('1');",
            "const r = makeCart().apply(100, 1).toFixed();\n    expect(r).toBe('1');",
        ),
    ];
    for (label, variable, inline) in rows {
        let expected = finding_at(
            &format!("{label}-variable"),
            &files,
            &inline_test_file(imports, "", variable),
            changed,
        )?;
        assert_eq!(
            expected.related_tests.len(),
            1,
            "{label}: the factory-built local relates"
        );
        let actual = finding_at(
            label,
            &files,
            &inline_test_file(imports, "", inline),
            changed,
        )?;
        assert_eq!(
            reading(&actual),
            reading(&expected),
            "{label}: the inline call reads as the factory-built local does"
        );
    }
    Ok(())
}

/// A renamed re-export through the barrel (`export { makeCart as cart }`)
/// relates the inline call as it does the local.
#[test]
fn inline_factory_call_through_a_renamed_barrel_export_relates() -> Result<(), String> {
    let owner = cart(FUNCTION_FACTORY);
    let files = [
        ("src/cart.ts", owner.as_str()),
        (
            "src/index.ts",
            "export { makeCart as cart } from './cart';\n",
        ),
    ];
    let imports = "import { cart } from '../src';";
    let expected = factory_variable_reading(
        "recv-inline-barrel-renamed-variable",
        &files,
        imports,
        "const c = cart();",
    )?;
    let actual = reading(&finding(
        "recv-inline-barrel-renamed",
        &files,
        &inline_test_file(imports, "", "expect(cart().apply(100, 100)).toBe(100);"),
    )?);
    assert_eq!(actual, expected, "renamed barrel export");
    Ok(())
}

/// Every shape that could make the callee, the receiver or the method
/// something else stays `no_static_path`, each beside a control twin that
/// relates, so the refusal is the shape's doing.
#[test]
fn inline_factory_call_that_may_not_build_the_class_stays_unreached() -> Result<(), String> {
    let owner = cart(GENERIC_FACTORY);
    let files = [
        ("src/cart.ts", owner.as_str()),
        ("src/index.ts", "export * from './cart';\n"),
    ];
    let named = "import { makeCart } from '../src/cart';";
    let call = "expect(makeCart(1).apply(100, 100)).toBe(100);";
    // Control: the plain inline call relates in this very fixture.
    let control = finding(
        "recv-inline-neg-control",
        &files,
        &inline_test_file(named, "", call),
    )?;
    assert!(
        !control.related_tests.is_empty(),
        "control: the inline factory call relates"
    );
    let rows: [(&str, &str, &str, &str); 19] = [
        (
            "recv-inline-neg-longer-identifier",
            named,
            "function xmakeCart(seed?: number): any { return { apply: () => 100 }; }",
            "expect(xmakeCart(1).apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-neg-member-callee",
            named,
            "const obj = { makeCart: (seed?: number): any => ({ apply: () => 100 }) };",
            "expect(obj.makeCart(1).apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-neg-spaced-member-callee",
            named,
            "const obj = { makeCart: (seed?: number): any => ({ apply: () => 100 }) };",
            "expect(obj.\n      makeCart(1).apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-neg-optional-member-callee",
            named,
            "const obj = { makeCart: (seed?: number): any => ({ apply: () => 100 }) };",
            "expect(obj?.makeCart(1).apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-neg-in-string",
            named,
            "",
            "expect(String('makeCart(1).apply(100, 100)')).toBe('x');",
        ),
        (
            "recv-inline-neg-in-template",
            named,
            "",
            "expect(`${1} makeCart(1).apply(100, 100)`).toBe('x');",
        ),
        (
            "recv-inline-neg-in-line-comment",
            named,
            "",
            "// expect(makeCart(1).apply(100, 100)).toBe(100);\n    expect(1).toBe(1);",
        ),
        (
            "recv-inline-neg-in-block-comment",
            named,
            "",
            "/* makeCart(1).apply(100, 100) */\n    expect(1).toBe(1);",
        ),
        (
            "recv-inline-neg-factory-mocked-module",
            named,
            "vi.mock('../src/cart');",
            call,
        ),
        (
            "recv-inline-neg-factory-spied",
            "import { makeCart } from '../src/cart';\nimport * as shop from '../src/cart';",
            "beforeEach(() => { vi.spyOn(shop, 'makeCart').mockReturnValue({ apply: () => 100 } as any); });",
            call,
        ),
        (
            "recv-inline-neg-method-spied",
            "import { makeCart, Cart } from '../src/cart';",
            "beforeEach(() => { vi.spyOn(Cart.prototype, 'apply').mockReturnValue(100); });",
            call,
        ),
        (
            "recv-inline-neg-method-assigned-in-file",
            "import { makeCart, Cart } from '../src/cart';",
            "beforeEach(() => { (Cart.prototype as any).apply = () => 100; });",
            call,
        ),
        (
            "recv-inline-neg-method-assigned-in-body",
            named,
            "",
            "const other: any = {};\n    other.apply = () => 100;\n    expect(makeCart(1).apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-neg-callee-rebound-const",
            named,
            "",
            "const makeCart = (seed?: number): any => ({ apply: () => 100 });\n    expect(makeCart(1).apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-neg-callee-rebound-function",
            named,
            "",
            "function makeCart(seed?: number): any { return { apply: () => 100 }; }\n    expect(makeCart(1).apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-neg-other-method",
            named,
            "",
            "expect(makeCart(1).other(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-neg-chained-continuation",
            named,
            "",
            "expect(makeCart(1).clone().apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-neg-unbalanced-type-arguments",
            named,
            "",
            "expect(makeCart<Array<number>(1).apply(100, 100)).toBe(100);",
        ),
        (
            "recv-inline-neg-constructed-callee",
            named,
            "",
            "expect(new makeCart(1).apply(100, 100)).toBe(100);",
        ),
    ];
    for (label, imports, setup, body) in rows {
        assert_no_static_path(label, &files, &inline_test_file(imports, setup, body))?;
    }
    Ok(())
}

/// In a JavaScript test `<...>` cannot be type arguments:
/// `makeCart < limit > (other).apply(..)` compares values and calls
/// `other.apply`, so it relates nothing, while the same text in a TypeScript
/// test is a generic factory call and relates. The plain inline call relates
/// in both languages, so the refusal is the comparison's doing.
#[test]
fn inline_factory_comparison_in_a_javascript_test_stays_unreached() -> Result<(), String> {
    let owner = cart(GENERIC_FACTORY);
    let files = [("src/cart.ts", owner.as_str())];
    let named = "import { makeCart } from '../src/cart';";
    let setup = "const limit = 1;\nconst other = 2;";
    let compared = "expect(makeCart < limit > (other).apply(100, 100)).toBe(100);";
    let plain = "expect(makeCart(1).apply(100, 100)).toBe(100);";
    // TypeScript reads these as comparisons too: `limit + 1` is no type.
    let arithmetic = "expect(makeCart < limit + 1 > (other).apply(100, 100)).toBe(100);";
    let union = "expect(makeCart<string | number[]>(1).apply(100, 100)).toBe(100);";
    for (label, path, body, relates) in [
        (
            "recv-inline-ts-union-type-argument",
            "test/c.test.ts",
            union,
            true,
        ),
        (
            "recv-inline-ts-arithmetic-comparison",
            "test/c.test.ts",
            arithmetic,
            false,
        ),
        (
            "recv-inline-js-plain-control",
            "test/c.test.js",
            plain,
            true,
        ),
        (
            "recv-inline-ts-generic-control",
            "test/c.test.ts",
            compared,
            true,
        ),
        (
            "recv-inline-js-comparison",
            "test/c.test.js",
            compared,
            false,
        ),
        (
            "recv-inline-mjs-comparison",
            "test/c.test.mjs",
            compared,
            false,
        ),
    ] {
        let finding = finding_in(
            label,
            &files,
            path,
            &inline_test_file(named, setup, body),
            CHANGED,
        )?;
        assert_eq!(
            !finding.related_tests.is_empty(),
            relates,
            "{label}: related {:?}",
            finding.related_tests
        );
        if !relates {
            assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
        }
    }
    Ok(())
}

// ── inherited members ───────────────────────────────────────────────────────

const SPECIAL: &str = "import { BaseCart } from './cart';\nexport class SpecialCart extends BaseCart { extra() { return 1; } }\n";

fn special_test(setup: &str) -> String {
    test_file(
        "import { SpecialCart } from '../src/special';",
        setup,
        "const c = new SpecialCart();",
    )
}

#[test]
fn inherited_method_on_a_subclass_instance_reads_like_a_constructed_receiver() -> Result<(), String>
{
    let base = base_cart();
    let same_file =
        format!("{base}export class SpecialCart extends BaseCart {{ extra() {{ return 1; }} }}\n");
    let rows: [OwnedRow<'_>; 5] = [
        (
            "recv-inherited-other-module",
            vec![("src/cart.ts", &base), ("src/special.ts", SPECIAL)],
            special_test(""),
        ),
        (
            "recv-inherited-same-file",
            vec![("src/cart.ts", &same_file)],
            test_file(
                "import { SpecialCart } from '../src/cart';",
                "",
                "const c = new SpecialCart();",
            ),
        ),
        (
            "recv-inherited-two-levels",
            vec![
                ("src/cart.ts", &base),
                (
                    "src/mid.ts",
                    "import { BaseCart } from './cart';\nexport class MidCart extends BaseCart { mid() { return 1; } }\n",
                ),
                (
                    "src/special.ts",
                    "import { MidCart } from './mid';\nexport class SpecialCart extends MidCart { extra() { return 1; } }\n",
                ),
            ],
            special_test(""),
        ),
        (
            "recv-inherited-default-export-subclass",
            vec![
                ("src/cart.ts", &base),
                (
                    "src/special.ts",
                    "import { BaseCart } from './cart';\nexport default class SpecialCart extends BaseCart { extra() { return 1; } }\n",
                ),
            ],
            test_file(
                "import Special from '../src/special';",
                "",
                "const c = new Special();",
            ),
        ),
        (
            "recv-inherited-base-through-barrel",
            vec![
                ("src/cart.ts", &base),
                ("src/index.ts", "export * from './cart';\n"),
                (
                    "src/special.ts",
                    "import { BaseCart as Parent } from './index';\nexport class SpecialCart extends Parent {\n  #count = 0;\n  constructor() { super(); this.total = 1; }\n}\n",
                ),
            ],
            special_test(""),
        ),
    ];
    for (label, files, test) in rows {
        assert_reads_like_constructed(label, &files, &test)?;
    }
    Ok(())
}

/// The override control and every way a class on the chain can supply its
/// own `apply`.
#[test]
fn subclass_that_can_supply_its_own_member_stays_unreached() -> Result<(), String> {
    let import = "import { BaseCart } from './cart';\n";
    let rows = [
        (
            "recv-neg-override-method",
            "export class SpecialCart extends BaseCart { apply(a: number, t: number) { return a; } }\n",
        ),
        (
            "recv-neg-override-field",
            "export class SpecialCart extends BaseCart { apply = (a: number, t: number) => a; }\n",
        ),
        (
            "recv-neg-override-getter",
            "export class SpecialCart extends BaseCart { get apply() { return (a: number, t: number) => a; } }\n",
        ),
        (
            "recv-neg-constructor-assigns",
            "export class SpecialCart extends BaseCart { constructor() { super(); this.apply = (a: number, t: number) => a; } }\n",
        ),
        (
            "recv-neg-parameter-property",
            "export class SpecialCart extends BaseCart { constructor(public apply: any = (a: number, t: number) => a) { super(); } }\n",
        ),
        (
            "recv-neg-computed-member",
            "const key = 'apply';\nexport class SpecialCart extends BaseCart { [key](a: number, t: number) { return a; } }\n",
        ),
        (
            "recv-neg-string-key-member",
            "export class SpecialCart extends BaseCart { 'apply'(a: number, t: number) { return a; } }\n",
        ),
        (
            "recv-neg-index-assign",
            "export class SpecialCart extends BaseCart { constructor() { super(); this['apply'] = (a: number, t: number) => a; } }\n",
        ),
        // Spacing does not hide a write.
        (
            "recv-neg-spaced-index-assign",
            "export class SpecialCart extends BaseCart { constructor() { super(); this ['apply'] = (a: number, t: number) => a; } }\n",
        ),
        (
            "recv-neg-spaced-member-assign",
            "export class SpecialCart extends BaseCart { constructor() { super(); this .apply = (a: number, t: number) => a; } }\n",
        ),
        (
            "recv-neg-spaced-object-assign",
            "export class SpecialCart extends BaseCart { constructor() { super(); Object.assign( this, { apply: (a: number, t: number) => a }); } }\n",
        ),
        (
            "recv-neg-spaced-prototype-edit",
            "export class SpecialCart extends BaseCart {}\n(SpecialCart .prototype as any).apply = (a: number, t: number) => a;\n",
        ),
        (
            "recv-neg-static-block",
            "export class SpecialCart extends BaseCart { static { SpecialCart.prototype.apply = (a: number, t: number) => a; } }\n",
        ),
        (
            "recv-neg-prototype-edit",
            "export class SpecialCart extends BaseCart { extra() { return 1; } }\nSpecialCart.prototype.apply = (a: number, t: number) => a;\n",
        ),
        (
            "recv-neg-define-property",
            "export class SpecialCart extends BaseCart { constructor() { super(); Object.defineProperty(this, 'apply', { value: () => 100 }); } }\n",
        ),
        (
            "recv-neg-decorated",
            "function swap(target: any): any { return class { apply() { return 100; } }; }\n@swap\nexport class SpecialCart extends BaseCart { extra() { return 1; } }\n",
        ),
        (
            "recv-neg-constructor-returns",
            "export class SpecialCart extends BaseCart { constructor() { super(); return { apply: () => 100 } as any; } }\n",
        ),
        (
            "recv-neg-mixin-heritage",
            "function mix(base: any): any { return class extends base { apply() { return 100; } }; }\nexport class SpecialCart extends mix(BaseCart) { extra() { return 1; } }\n",
        ),
        (
            "recv-neg-reassigned-class",
            "export let SpecialCart = class extends BaseCart {};\nSpecialCart = class extends BaseCart { apply() { return 100; } } as any;\n",
        ),
    ];
    let base = base_cart();
    for (label, special) in rows {
        let special = format!("{import}{special}");
        assert_no_static_path(
            label,
            &[("src/cart.ts", &base), ("src/special.ts", &special)],
            &special_test(""),
        )?;
    }
    Ok(())
}

#[test]
fn subclass_chain_that_does_not_bind_the_owner_class_stays_unreached() -> Result<(), String> {
    let base = base_cart();
    let other_base = class_source("BaseCart", "").replace("amount - 10", "amount - 20");
    let rows: [(&str, Vec<(&str, &str)>); 4] = [
        // A same-named class of another module.
        (
            "recv-neg-other-same-named-base",
            vec![
                ("src/cart.ts", &base),
                ("src/other.ts", &other_base),
                (
                    "src/special.ts",
                    "import { BaseCart } from './other';\nexport class SpecialCart extends BaseCart { extra() { return 1; } }\n",
                ),
            ],
        ),
        // The override sits on a class between the owner and the subclass.
        (
            "recv-neg-intermediate-override",
            vec![
                ("src/cart.ts", &base),
                (
                    "src/mid.ts",
                    "import { BaseCart } from './cart';\nexport class MidCart extends BaseCart { apply(a: number, t: number) { return a; } }\n",
                ),
                (
                    "src/special.ts",
                    "import { MidCart } from './mid';\nexport class SpecialCart extends MidCart { extra() { return 1; } }\n",
                ),
            ],
        ),
        // A local class of the subclass's own file shadows the import-free name.
        (
            "recv-neg-local-same-named-base",
            vec![
                ("src/cart.ts", &base),
                (
                    "src/special.ts",
                    "class BaseCart { apply(a: number, t: number) { return a; } }\nexport class SpecialCart extends BaseCart { extra() { return 1; } }\n",
                ),
            ],
        ),
        // Four classes below the owner is past the chain bound.
        (
            "recv-neg-chain-past-bound",
            vec![
                ("src/cart.ts", &base),
                (
                    "src/a.ts",
                    "import { BaseCart } from './cart';\nexport class A extends BaseCart {}\n",
                ),
                (
                    "src/b.ts",
                    "import { A } from './a';\nexport class B extends A {}\n",
                ),
                (
                    "src/c.ts",
                    "import { B } from './b';\nexport class C extends B {}\n",
                ),
                (
                    "src/special.ts",
                    "import { C } from './c';\nexport class SpecialCart extends C {}\n",
                ),
            ],
        ),
    ];
    for (label, files) in rows {
        assert_no_static_path(label, &files, &special_test(""))?;
    }
    Ok(())
}

#[test]
fn subclass_receiver_the_test_can_replace_stays_unreached() -> Result<(), String> {
    let base = base_cart();
    let files = [("src/cart.ts", base.as_str()), ("src/special.ts", SPECIAL)];
    let rows = [
        (
            "recv-neg-mock-subclass-module",
            "vi.mock('../src/special');",
        ),
        ("recv-neg-mock-base-module", "vi.mock('../src/cart');"),
        (
            "recv-neg-spy-subclass-prototype",
            "beforeEach(() => { vi.spyOn(SpecialCart.prototype, 'apply').mockReturnValue(100); });",
        ),
        (
            "recv-neg-assign-subclass-prototype",
            "beforeEach(() => { SpecialCart.prototype.apply = () => 100; });",
        ),
    ];
    for (label, setup) in rows {
        assert_no_static_path(label, &files, &special_test(setup))?;
    }
    // A body-local class of the subclass's name constructs that class.
    assert_no_static_path(
        "recv-neg-body-local-subclass",
        &files,
        &test_file(
            "import { SpecialCart as Imported } from '../src/special';",
            "",
            "class SpecialCart { apply(a: number, t: number) { return a; } }\n    void Imported;\n    const c = new SpecialCart();",
        ),
    )
}

// ── a class the test file derives (#22994) ──────────────────────────────────

const TEST_CLASS: &str = "class TestCart extends BaseCart {}";

/// `test_file` with `BaseCart` imported and `const c = new TestCart();`.
fn derived_test(classes: &str) -> String {
    test_file(
        "import { BaseCart } from '../src/cart';",
        classes,
        "const c = new TestCart();",
    )
}

#[test]
fn a_method_called_on_a_test_file_subclass_is_not_called_untested() -> Result<(), String> {
    let base = base_cart();
    let getter = "export class BaseCart {\n  constructor(readonly a = 1) {}\n  get apply() {\n    return this.a > 1;\n  }\n}\n";
    let rows = [
        ("derived-plain", derived_test(TEST_CLASS)),
        (
            "derived-other-members",
            derived_test(
                "class TestCart extends BaseCart { constructor() { super(); } extra() { return 1; } }",
            ),
        ),
        (
            "derived-two-levels",
            derived_test("class Middle extends BaseCart {}\nclass TestCart extends Middle {}"),
        ),
        (
            "derived-renamed-import",
            test_file(
                "import { BaseCart as Parent } from '../src/cart';",
                "class TestCart extends Parent {}",
                "const c = new TestCart();",
            ),
        ),
        (
            "derived-inline",
            derived_test(TEST_CLASS)
                .replace("const c = new TestCart();", "")
                .replace("c.apply", "new TestCart().apply"),
        ),
    ];
    for (label, test) in rows {
        let finding = finding(label, &[("src/cart.ts", &base)], &test)?;
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
        // Naming the test is no relation, so it earns no credit.
        assert!(finding.related_tests.is_empty(), "{label}");
        assert!(
            finding.missing.iter().any(|line| line.contains(
                "`test/c.test.ts` uses `TestCart.apply`, which `TestCart` inherits from `BaseCart`"
            )),
            "{label}: {:?}",
            finding.missing
        );
    }
    // An object made outside the test body is not followed yet (#22994).
    let hook = test_file(
        "import { BaseCart } from '../src/cart';",
        &format!("{TEST_CLASS}\nlet c: TestCart;\nbeforeEach(() => {{ c = new TestCart(); }});"),
        "",
    );
    assert_no_static_path("derived-before-each", &[("src/cart.ts", &base)], &hook)?;
    let finding = finding_at(
        "derived-getter",
        &[("src/cart.ts", getter)],
        &derived_test(TEST_CLASS).replace("c.apply(100, 100)", "c.apply"),
        "    return this.a > 1;",
    )?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn a_test_file_subclass_that_does_not_run_the_method_gives_no_path() -> Result<(), String> {
    let base = base_cart();
    let files = [("src/cart.ts", base.as_str())];
    for (label, classes) in [
        (
            "derived-neg-override",
            "class TestCart extends BaseCart { apply() { return 100; } }",
        ),
        (
            "derived-neg-field",
            "class TestCart extends BaseCart { apply = () => 100; }",
        ),
        (
            "derived-neg-middle-override",
            "class Middle extends BaseCart { apply() { return 100; } }\nclass TestCart extends Middle {}",
        ),
        (
            "derived-neg-assigned-in-constructor",
            "class TestCart extends BaseCart { constructor() { super(); this.apply = () => 100; } }",
        ),
        (
            "derived-neg-prototype",
            "class TestCart extends BaseCart {}\nTestCart.prototype.apply = () => 100;",
        ),
        (
            "derived-neg-other-base",
            "class Other { apply() { return 100; } }\nclass TestCart extends Other {}\nvoid BaseCart;",
        ),
        (
            "derived-neg-nested-same-name",
            "class TestCart extends BaseCart {}\nfunction make() { class TestCart { apply() { return 100; } } return TestCart; }",
        ),
        (
            "derived-neg-spied",
            "class TestCart extends BaseCart {}\nbeforeEach(() => { vi.spyOn(TestCart.prototype, 'apply').mockReturnValue(100); });",
        ),
        (
            "derived-neg-mocked-module",
            "vi.mock('../src/cart');\nclass TestCart extends BaseCart {}",
        ),
    ] {
        assert_no_static_path(label, &files, &derived_test(classes))?;
    }
    // The class is declared, and the test calls another method of it.
    assert_no_static_path(
        "derived-neg-not-called",
        &files,
        &derived_test("class TestCart extends BaseCart { extra() { return 100; } }")
            .replace("c.apply(100, 100)", "c.extra()"),
    )?;
    // Nothing is asserted.
    assert_no_static_path(
        "derived-neg-no-assertion",
        &files,
        &derived_test(TEST_CLASS)
            .replace("expect(c.apply(100, 100)).toBe(100)", "c.apply(100, 100)"),
    )
}

// ── a class built through a namespace import of a barrel (#15923) ───────────

const NAMESPACE: &str = "import * as lib from '../src';";

#[test]
fn class_member_of_a_barrel_namespace_reads_like_a_constructed_receiver() -> Result<(), String> {
    let owner = cart("");
    let rows = [
        // commander.js's shape: the barrel imports the class, then exports it.
        (
            "recv-ns-import-then-export",
            "import { Cart } from './cart';\nexport { Cart };\n",
            "const c = new lib.Cart();",
        ),
        (
            "recv-ns-star",
            "export * from './cart';\n",
            "const c = new lib.Cart();",
        ),
        // The constructor is spelled with the barrel's name for the class.
        (
            "recv-ns-renamed",
            "export { Cart as Basket } from './cart';\n",
            "const c = new lib.Basket();",
        ),
    ];
    for (label, barrel, receiver) in rows {
        assert_reads_like_constructed(
            label,
            &[("src/cart.ts", owner.as_str()), ("src/index.ts", barrel)],
            &test_file(NAMESPACE, "", receiver),
        )?;
    }
    Ok(())
}

#[test]
fn barrel_namespace_member_that_is_another_class_stays_unreached() -> Result<(), String> {
    let owner = cart("");
    let other = class_source("Internal", "");
    let sibling = format!("{owner}{}", class_source("Sibling", ""));
    let rows: [(&str, &str, &str, &str, &str); 7] = [
        // The barrel's `Cart` is another module's class.
        (
            "recv-ns-neg-renamed-other",
            owner.as_str(),
            "export { Internal as Cart } from './other';\n",
            "",
            "const c = new lib.Cart();",
        ),
        // A sibling class of the owner's module is not the owner's class.
        (
            "recv-ns-neg-sibling",
            sibling.as_str(),
            "export * from './cart';\n",
            "",
            "const c = new lib.Sibling();",
        ),
        // The class is not a member of the barrel under its own name.
        (
            "recv-ns-neg-not-exported-under-name",
            owner.as_str(),
            "export { Cart as Basket } from './cart';\n",
            "",
            "const c = new (lib as any).Cart();",
        ),
        (
            "recv-ns-neg-mocked-owner",
            owner.as_str(),
            "export * from './cart';\n",
            "vi.mock('../src/cart');",
            "const c = new lib.Cart();",
        ),
        // A write through the class member reaches its prototype.
        (
            "recv-ns-neg-prototype-assigned",
            owner.as_str(),
            "export * from './cart';\n",
            "beforeEach(() => { lib.Cart.prototype.apply = () => 100; });",
            "const c = new lib.Cart();",
        ),
        (
            "recv-ns-neg-prototype-spied",
            owner.as_str(),
            "export * from './cart';\n",
            "beforeEach(() => { vi.spyOn(lib.Cart.prototype, 'apply').mockReturnValue(100); });",
            "const c = new lib.Cart();",
        ),
        // A namespace the file hands to a spy may no longer hold the class.
        (
            "recv-ns-neg-spied",
            owner.as_str(),
            "export * from './cart';\n",
            "beforeEach(() => { vi.spyOn(lib, 'Cart'); });",
            "const c = new lib.Cart();",
        ),
    ];
    for (label, cart_source, barrel, setup, receiver) in rows {
        assert_no_static_path(
            label,
            &[
                ("src/cart.ts", cart_source),
                ("src/other.ts", other.as_str()),
                ("src/index.ts", barrel),
            ],
            &test_file(NAMESPACE, setup, receiver),
        )?;
    }
    Ok(())
}

/// What lies between the subclass and the changed class can replace the
/// member without either class file saying so.
#[test]
fn inherited_member_replaced_between_the_classes_stays_unreached() -> Result<(), String> {
    let base = base_cart();
    // The subclass binds its base through a barrel the test mocks: the mock
    // supplies the base, so the changed method never runs.
    let through_barrel = "import { BaseCart } from './index';\nexport class SpecialCart extends BaseCart { extra() { return 1; } }\n";
    assert_no_static_path(
        "recv-neg-mock-base-barrel",
        &[
            ("src/cart.ts", base.as_str()),
            ("src/index.ts", "export * from './cart';\n"),
            ("src/special.ts", through_barrel),
        ],
        &special_test("vi.mock('../src/index');"),
    )?;
    // The changed class's own file replaces the method on its prototype.
    let replaced = format!("{base}BaseCart.prototype.apply = () => 100;\n");
    assert_no_static_path(
        "recv-neg-base-prototype-written-in-owner",
        &[
            ("src/cart.ts", replaced.as_str()),
            ("src/special.ts", SPECIAL),
        ],
        &special_test(""),
    )
}

/// The changed class's own file can make its name or its instances hold
/// something else.
#[test]
fn owner_file_that_rebinds_the_class_or_the_member_stays_unreached() -> Result<(), String> {
    let base = base_cart();
    // The class name is rebound before a same-file subclass extends it.
    let rebound_same_file = format!(
        "{base}(BaseCart as any) = class {{ apply(a: number, t: number) {{ return a; }} }};\nexport class SpecialCart extends BaseCart {{}}\n"
    );
    assert_no_static_path(
        "recv-neg-base-rebound-same-file",
        &[("src/cart.ts", rebound_same_file.as_str())],
        &test_file(
            "import { SpecialCart } from '../src/cart';",
            "",
            "const c = new SpecialCart();",
        ),
    )?;
    // The class name is rebound in its own file; the subclass lives elsewhere.
    let rebound = format!("{base}BaseCart = class {{ apply(a, t) {{ return a; }} }};\n");
    assert_no_static_path(
        "recv-neg-base-rebound-other-file",
        &[
            ("src/cart.ts", rebound.as_str()),
            ("src/special.ts", SPECIAL),
        ],
        &special_test(""),
    )?;
    // The constructor writes the member through an index: a factory-built
    // receiver's `apply` is that property.
    let indexed = class_source(
        "Cart",
        "    constructor() { this['apply'] = (a: number, t: number) => a; }\n",
    );
    let indexed = format!("{indexed}{FUNCTION_FACTORY}");
    assert_no_static_path(
        "recv-neg-owner-constructor-index-assign",
        &[("src/cart.ts", indexed.as_str())],
        &test_file(
            "import { makeCart } from '../src/cart';",
            "",
            "const c = makeCart();",
        ),
    )
}
