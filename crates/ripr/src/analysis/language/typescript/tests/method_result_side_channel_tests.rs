//! A local holding a method call's result is the owner's return value, not a
//! side channel for a changed effect (#18404, extending #17392).
//!
//! The changed line is a side-effect push inside `Cart.apply`
//! (`this.items.push(amount)`, the shape of ts-pattern's
//! `patterns.push(...)` inside `MatchExpression.with`), and `apply` returns a
//! value the push does not feed. A test that binds `apply`'s result (or a
//! chain continued past it) to a local and asserts that local observes the
//! return value, exactly as `expect(c.apply(..))` does, so it must not
//! confirm the push: every receiver form reads `weakly_exposed`. A test that
//! asserts the side-channel object itself (`c.items`, or a local read of it)
//! keeps its `exposed` credit.
//!
//! Every case runs `TypeScriptAdapter::analyze_diff` over a real workspace
//! and asserts the test is related before it asserts the class.

use super::*;

const CHANGED: &str = "            this.items.push(amount);";

/// `Cart.apply` pushes into `this.items` above the threshold and returns a
/// fresh `Cart` (the ts-pattern builder shape) whose `done()` reads `total`,
/// never `items`. `makeCart` is an instance factory of the class.
const OWNER: &str = "export class Cart {\n    items: number[] = [];\n    total = 0;\n    apply(amount: number, threshold: number): Cart {\n        if (amount > threshold) {\n            this.items.push(amount);\n        }\n        return new Cart();\n    }\n    done(): number {\n        return this.total;\n    }\n}\nexport function makeCart(): Cart {\n    return new Cart();\n}\n";

fn test_file(body: &str) -> String {
    format!(
        "import {{ describe, it, expect }} from 'vitest';\nimport {{ Cart, makeCart }} from '../src/cart';\ndescribe('cart', () => {{\n  it('applies', async () => {{\n    {body}\n  }});\n}});\n"
    )
}

fn finding(label: &str, body: &str) -> Result<Finding, String> {
    finding_in(label, OWNER, body)
}

fn finding_in(label: &str, owner_source: &str, body: &str) -> Result<Finding, String> {
    let line = owner_source
        .lines()
        .position(|line| line == CHANGED)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: the changed line is missing from the owner"))?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/cart.ts"), owner_source)?;
    ts_write_file(&root.join("test/c.test.ts"), &test_file(body))?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/cart.ts", &[(line, CHANGED)])],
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
                .is_some_and(|owner| owner.0.ends_with("::apply"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `apply`"))?;
    assert_eq!(
        finding.related_tests.len(),
        1,
        "{label}: the test relates to `apply`, related: {:?}",
        finding.related_tests
    );
    Ok(finding)
}

/// Every receiver form, bound to a local (or returned by a test-local wrapper
/// function) and asserted, reads `weakly_exposed`: the value is `apply`'s
/// return value or one derived from it, not the pushed items.
#[test]
fn local_holding_a_method_call_result_does_not_confirm_the_side_channel() -> Result<(), String> {
    let rows = [
        (
            "mrsc-variable-receiver",
            "const c = new Cart();\n    const r = c.apply(100, 1);\n    expect(r).toEqual(new Cart());",
        ),
        (
            "mrsc-inline-new-receiver",
            "const r = new Cart().apply(100, 1);\n    expect(r).toEqual(new Cart());",
        ),
        (
            "mrsc-factory-variable-receiver",
            "const c = makeCart();\n    const r = c.apply(100, 1);\n    expect(r).toEqual(new Cart());",
        ),
        (
            "mrsc-inline-factory-receiver",
            "const r = makeCart().apply(100, 1);\n    expect(r).toEqual(new Cart());",
        ),
        (
            // ts-pattern: `match(x).with(..).with(..).exhaustive()`.
            "mrsc-continued-chain",
            "const r = makeCart()\n      .apply(100, 1)\n      .apply(5, 1)\n      .done();\n    expect(r).toBe(0);",
        ),
        (
            "mrsc-continued-chain-unknown-link",
            "const r = makeCart().apply(100, 1).done().toFixed();\n    expect(r).toBe('0');",
        ),
        (
            "mrsc-optional-call",
            "const c = makeCart();\n    const r = c?.apply(100, 1);\n    expect(r).toEqual(new Cart());",
        ),
        (
            "mrsc-awaited",
            "const c = new Cart();\n    const r = await c.apply(100, 1);\n    expect(r).toEqual(new Cart());",
        ),
        (
            "mrsc-two-hop-local",
            "const c = new Cart();\n    const m = c.apply(100, 1);\n    const r = m.done();\n    expect(r).toBe(0);",
        ),
        (
            "mrsc-member-call-on-result-local",
            "const m = makeCart().apply(100, 1);\n    expect(m.done()).toBe(0);",
        ),
        (
            // ts-pattern: `const f = (x) =>\n  match(x)\n    .with(..)\n    .run();`
            "mrsc-concise-arrow-wrapper",
            "const f = (n: number) =>\n      makeCart()\n        .apply(n, 1)\n        .done();\n    expect(f(100)).toBe(0);",
        ),
        (
            "mrsc-block-arrow-wrapper",
            "const f = (n: number) => {\n      return new Cart().apply(n, 1).done();\n    };\n    expect(f(100)).toBe(0);",
        ),
        (
            // ts-pattern: `const last = <a>(xs: a[]) =>\n  match<a[], Option<a>>(xs)..`
            "mrsc-generic-arrow-wrapper",
            "const f = <T extends number>(n: T): number =>\n      new Cart()\n        .apply(n, 1)\n        .done();\n    expect(f(100)).toBe(0);",
        ),
        (
            "mrsc-local-bound-to-wrapper-call",
            "const f = (n: number) => new Cart().apply(n, 1);\n    const r = f(100);\n    expect(r).toEqual(new Cart());",
        ),
        (
            "mrsc-parenthesized-awaited-result",
            "const c = new Cart();\n    const v = (await c.apply(100, 1)).done();\n    expect(v).toBe(0);",
        ),
        (
            "mrsc-parenthesized-cast-result",
            "const v = ((new Cart().apply(100, 1)) as Cart).done();\n    expect(v).toBe(0);",
        ),
        (
            "mrsc-alias-of-result-local",
            "const m = makeCart().apply(100, 1);\n    const r = m;\n    expect(r).toEqual(new Cart());",
        ),
    ];
    let mut confirmed = Vec::new();
    for (label, body) in rows {
        let class = finding(label, body)?.class;
        if class != ExposureClass::WeaklyExposed {
            confirmed.push((label, class));
        }
    }
    assert!(
        confirmed.is_empty(),
        "a local holding `apply`'s result must not confirm the push: {confirmed:?}"
    );
    Ok(())
}

/// The inline `expect(c.apply(..))` already reads `weakly_exposed`; the bound
/// local now reads the same, so the two spellings of one test agree.
#[test]
fn bound_method_result_reads_like_the_inline_method_call() -> Result<(), String> {
    let inline = finding(
        "mrsc-inline-call",
        "const c = new Cart();\n    expect(c.apply(100, 1)).toEqual(new Cart());",
    )?;
    let bound = finding(
        "mrsc-bound-call",
        "const c = new Cart();\n    const r = c.apply(100, 1);\n    expect(r).toEqual(new Cart());",
    )?;
    assert_eq!(inline.class, ExposureClass::WeaklyExposed, "inline call");
    assert_eq!(bound.class, inline.class, "bound local reads as inline");
    Ok(())
}

/// An assertion on the side-channel object itself keeps its credit: the
/// pushed `items` read directly, through a local read of the receiver's
/// field, through a wrapper that calls `apply` and returns `items`, or
/// through a local whose initializer calls `apply` only inside a callback (a
/// capture of the effect, not `apply`'s result).
#[test]
fn side_channel_observers_keep_their_credit() -> Result<(), String> {
    let rows = [
        (
            "mrsc-keep-receiver-field",
            "const c = new Cart();\n    c.apply(100, 1);\n    expect(c.items).toEqual([100]);",
        ),
        (
            "mrsc-keep-factory-receiver-field",
            "const c = makeCart();\n    c.apply(100, 1);\n    expect(c.items).toEqual([100]);",
        ),
        (
            "mrsc-keep-local-field-read",
            "const c = new Cart();\n    c.apply(100, 1);\n    const items = c.items;\n    expect(items).toEqual([100]);",
        ),
        (
            "mrsc-keep-wrapper-returning-the-side-channel",
            "const c = new Cart();\n    const f = (n: number) => {\n      c.apply(n, 1);\n      return c.items;\n    };\n    expect(f(100)).toEqual([100]);",
        ),
        (
            "mrsc-keep-callback-capture",
            "const c = new Cart();\n    const capture = (run: () => unknown) => {\n      run();\n      return c.items;\n    };\n    const seen = capture(() => c.apply(100, 1));\n    expect(seen).toEqual([100]);",
        ),
    ];
    let mut lost = Vec::new();
    for (label, body) in rows {
        let class = finding(label, body)?.class;
        if class != ExposureClass::Exposed {
            lost.push((label, class));
        }
    }
    assert!(
        lost.is_empty(),
        "an observer of the pushed items keeps its credit: {lost:?}"
    );
    Ok(())
}

/// A field or index read off the method's result may be the object the change
/// writes (here `apply` returns `this`), so it keeps the side-channel reading
/// however the result is spelled. The bare result beside it does not.
#[test]
fn a_field_read_off_the_method_result_keeps_its_credit() -> Result<(), String> {
    let returns_self = OWNER.replace(
        "        return new Cart();\n    }\n    done",
        "        return this;\n    }\n    done",
    );
    assert_ne!(returns_self, OWNER, "the owner returns itself");
    for (label, body) in [
        (
            "mrsc-field-of-result",
            "const r = new Cart().apply(100, 1);\n    expect(r.items).toEqual([100]);",
        ),
        (
            "mrsc-index-of-field",
            "const r = makeCart().apply(100, 1);\n    expect(r.items[0]).toBe(100);",
        ),
        (
            "mrsc-field-in-initializer",
            "const seen = makeCart().apply(100, 1).items;\n    expect(seen).toEqual([100]);",
        ),
        (
            "mrsc-field-of-wrapper-call",
            "const f = (n: number) => new Cart().apply(n, 1);\n    const seen = f(100).items;\n    expect(seen).toEqual([100]);",
        ),
    ] {
        assert_eq!(
            finding_in(label, &returns_self, body)?.class,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    let bare = finding_in(
        "mrsc-bare-result-of-self",
        &returns_self,
        "const r = new Cart().apply(100, 1).done();\n    expect(r).toBe(0);",
    )?;
    assert_eq!(bare.class, ExposureClass::WeaklyExposed);
    Ok(())
}
