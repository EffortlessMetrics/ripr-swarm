//! Method-owner relations through receivers built outside the test body: in
//! an enclosing `describe`, in a `beforeEach`/`beforeAll` hook, or through a
//! default or namespace import of the owner's class. Each of these reached the
//! method at runtime but was reported `no_static_path` (2026-09-27 re-walk).

use super::*;

const CART: &str = "export class Cart {\n  private items: number[] = [];\n\n  add(qty: number): void {\n    this.items.push(qty);\n  }\n\n  total(): number {\n    return this.items.reduce((a, b) => a + b, 1);\n  }\n}\n";
const TOTAL_LINE: (usize, &str) = (9, "    return this.items.reduce((a, b) => a + b, 1);");

fn total_finding(label: &str, owner_source: &str, test_source: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/cart.ts"), owner_source)?;
    ts_write_file(&root.join("tests/cart.test.ts"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/cart.ts", &[TOTAL_LINE])],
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
                .is_some_and(|owner| owner.0.ends_with("total"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `total`"))
}

fn assert_related(label: &str, test_source: &str) -> Result<(), String> {
    let finding = total_finding(label, CART, test_source)?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::Yes,
        "{label}: the test calls `total` on a Cart, evidence: {:?}",
        finding.evidence
    );
    assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    Ok(())
}

fn assert_unrelated(label: &str, test_source: &str) -> Result<(), String> {
    let finding = total_finding(label, CART, test_source)?;
    assert!(
        relates_no_test(&finding),
        "{label}: the receiver is not a Cart, {:?}, evidence: {:?}",
        finding.class,
        finding.evidence
    );
    Ok(())
}

#[test]
fn receiver_assigned_in_before_each_relates() -> Result<(), String> {
    assert_related(
        "before-each",
        "import { describe, it, expect, beforeEach } from 'vitest';\nimport { Cart } from '../src/cart';\n\ndescribe('Cart', () => {\n  let cart: Cart;\n  beforeEach(() => {\n    cart = new Cart();\n  });\n\n  it('totals', () => {\n    cart.add(2);\n    expect(cart.total()).toBe(3);\n  });\n});\n",
    )
}

#[test]
fn receiver_declared_in_enclosing_describe_relates() -> Result<(), String> {
    assert_related(
        "describe-const",
        "import { describe, it, expect } from 'vitest';\nimport { Cart } from '../src/cart';\n\ndescribe('Cart', () => {\n  const cart = new Cart();\n  describe('empty', () => {\n    it('totals', () => {\n      expect(cart.total()).toBe(1);\n    });\n  });\n});\n",
    )
}

#[test]
fn receiver_built_through_namespace_import_relates() -> Result<(), String> {
    assert_related(
        "namespace",
        "import { it, expect } from 'vitest';\nimport * as shop from '../src/cart';\n\nit('totals', () => {\n  const cart = new shop.Cart();\n  expect(cart.total()).toBe(1);\n});\n",
    )
}

#[test]
fn receiver_built_through_default_import_relates() -> Result<(), String> {
    let owner = CART.replacen("export class Cart", "export default class Cart", 1);
    let finding = total_finding(
        "default-import",
        &owner,
        "import { it, expect } from 'vitest';\nimport Basket from '../src/cart';\n\nit('totals', () => {\n  const cart = new Basket();\n  expect(cart.total()).toBe(1);\n});\n",
    )?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::Yes,
        "{:?}",
        finding.evidence
    );
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn default_import_of_a_named_class_does_not_relate() -> Result<(), String> {
    // `Cart` is a named export; the default import is some other value.
    assert_unrelated(
        "default-import-named-class",
        "import { it, expect } from 'vitest';\nimport Basket from '../src/cart';\n\nit('totals', () => {\n  const cart = new Basket();\n  expect(cart.total()).toBe(1);\n});\n",
    )
}

#[test]
fn body_local_shadows_scope_receiver() -> Result<(), String> {
    assert_unrelated(
        "body-shadow",
        "import { describe, it, expect, beforeEach } from 'vitest';\nimport { Cart } from '../src/cart';\n\ndescribe('Cart', () => {\n  let cart: Cart;\n  beforeEach(() => {\n    cart = new Cart();\n  });\n\n  it('totals', () => {\n    const cart = { total: () => 1 };\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn sibling_describe_setup_does_not_leak() -> Result<(), String> {
    assert_unrelated(
        "sibling-describe",
        "import { describe, it, expect, beforeEach } from 'vitest';\nimport { Cart } from '../src/cart';\n\nconst cart = { total: () => 1 };\n\ndescribe('a', () => {\n  let other: Cart;\n  beforeEach(() => {\n    other = new Cart();\n  });\n});\n\ndescribe('b', () => {\n  it('totals', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn after_each_hook_is_not_setup() -> Result<(), String> {
    assert_unrelated(
        "after-each",
        "import { describe, it, expect, afterEach } from 'vitest';\nimport { Cart } from '../src/cart';\n\ndescribe('Cart', () => {\n  let cart: Cart;\n  afterEach(() => {\n    cart = new Cart();\n  });\n\n  it('totals', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn skipped_test_is_not_setup() -> Result<(), String> {
    assert_unrelated(
        "skipped-test",
        "import { describe, it, expect } from 'vitest';\nimport { Cart } from '../src/cart';\n\ndescribe('Cart', () => {\n  let cart: Cart;\n  it.skip('skipped', () => {\n    cart = new Cart();\n  });\n\n  it('totals', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn scope_receiver_also_assigned_something_else_is_ambiguous() -> Result<(), String> {
    assert_unrelated(
        "reassigned",
        "import { describe, it, expect, beforeEach } from 'vitest';\nimport { Cart } from '../src/cart';\n\ndescribe('Cart', () => {\n  let cart: any;\n  beforeEach(() => {\n    cart = new Cart();\n    cart = { total: () => 1 };\n  });\n\n  it('totals', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

// ── Adversarial shapes (review of the first candidate): each binds the
// receiver or the constructor name to something other than a Cart. ──────────

const HEAD: &str = "import { describe, it, expect, beforeEach } from 'vitest';\nimport { Cart } from '../src/cart';\nimport * as shop from '../src/cart';\n";

fn unrelated_with_head(label: &str, rest: &str) -> Result<(), String> {
    assert_unrelated(label, &format!("{HEAD}{rest}"))
}

#[test]
fn body_reassigns_scope_receiver() -> Result<(), String> {
    unrelated_with_head(
        "adv-body-reassign",
        "describe('C', () => {\n  let cart: any;\n  beforeEach(() => {\n    cart = new Cart();\n  });\n  it('t', () => {\n    cart = { total: () => 1 };\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn nested_destructuring_shadows_outer_receiver() -> Result<(), String> {
    unrelated_with_head(
        "adv-destructure",
        "const fakes = { cart: { total: () => 1 } };\ndescribe('C', () => {\n  const cart = new Cart();\n  describe('inner', () => {\n    const { cart } = fakes;\n    it('t', () => {\n      expect(cart.total()).toBe(1);\n    });\n  });\n});\n",
    )
}

#[test]
fn test_each_parameter_shadows_scope_receiver() -> Result<(), String> {
    unrelated_with_head(
        "adv-it-each",
        "describe('C', () => {\n  const cart = new Cart();\n  it.each([[{ total: () => 1 }]])('t %s', (cart) => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn describe_each_parameter_shadows_file_receiver() -> Result<(), String> {
    unrelated_with_head(
        "adv-describe-each",
        "const cart = new Cart();\ndescribe.each([[{ total: () => 1 }]])('C %s', (cart) => {\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn inner_single_line_async_hook_shadows_outer_receiver() -> Result<(), String> {
    unrelated_with_head(
        "adv-async-hook",
        "const makeFake = async () => ({ total: () => 1 });\ndescribe('C', () => {\n  const cart = new Cart();\n  describe('inner', () => {\n    let cart: any;\n    beforeEach(async () => { cart = await makeFake(); });\n    it('t', () => {\n      expect(cart.total()).toBe(1);\n    });\n  });\n});\n",
    )
}

#[test]
fn second_assignment_on_one_line_is_ambiguous() -> Result<(), String> {
    unrelated_with_head(
        "adv-one-line",
        "describe('C', () => {\n  let cart: any;\n  beforeEach(() => { cart = new Cart(); cart = { total: () => 1 }; });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn conditional_hook_assignment_is_ambiguous() -> Result<(), String> {
    unrelated_with_head(
        "adv-conditional",
        "describe('C', () => {\n  let cart: any;\n  beforeEach(() => {\n    cart = new Cart();\n    if (process.env.FAKE) {\n      cart = { total: () => 1 };\n    }\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn hook_local_declaration_does_not_leak() -> Result<(), String> {
    assert_unrelated(
        "adv-hook-local",
        "import { describe, it, expect, beforeEach } from 'vitest';\nimport { Cart } from '../src/cart';\nimport { cart } from './fixtures';\n\ndescribe('C', () => {\n  beforeEach(() => {\n    const cart = new Cart();\n    cart.add(1);\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn helper_local_template_and_comment_do_not_bind() -> Result<(), String> {
    assert_unrelated(
        "adv-text-only",
        "import { describe, it, expect, beforeEach } from 'vitest';\nimport { Cart } from '../src/cart';\nimport { cart } from './fixtures';\n\nconst make = () => {\n  const cart = new Cart();\n  return cart;\n};\nconst snippet = `\n  cart = new Cart();\n`;\ndescribe('C', () => {\n  beforeEach(() => {\n    /*\n    cart = new Cart();\n    */\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn scope_class_shadow_constructs_something_else() -> Result<(), String> {
    unrelated_with_head(
        "adv-class-shadow",
        "describe('C', () => {\n  const Cart = class { total() { return 1; } };\n  const cart = new Cart();\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn body_namespace_shadow_constructs_something_else() -> Result<(), String> {
    unrelated_with_head(
        "adv-ns-shadow",
        "it('t', () => {\n  const shop = { Cart: class { total() { return 1; } } };\n  const cart = new shop.Cart();\n  expect(cart.total()).toBe(1);\n});\n",
    )
}

#[test]
fn namespace_member_of_default_exported_class_does_not_relate() -> Result<(), String> {
    let owner = CART.replacen("export class Cart", "export default class Cart", 1);
    let finding = total_finding(
        "adv-ns-default",
        &owner,
        "import { it, expect } from 'vitest';\nimport * as shop from '../src/cart';\n\nit('t', () => {\n  const other = new shop.Cart();\n  expect(other.total()).toBe(1);\n});\n",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::NoStaticPath,
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn multi_binding_declaration_credits_only_the_constructed_name() -> Result<(), String> {
    unrelated_with_head(
        "adv-multi-binding",
        "describe('C', () => {\n  let fake = { total: () => 1 }, real = new Cart();\n  it('t', () => {\n    expect(fake.total()).toBe(1);\n  });\n});\n",
    )?;
    assert_related(
        "multi-binding-real",
        &format!(
            "{HEAD}describe('C', () => {{\n  let fake = {{ total: () => 1 }}, real = new Cart();\n  it('t', () => {{\n    expect(real.total()).toBe(1);\n  }});\n}});\n"
        ),
    )
}

#[test]
fn single_line_hook_assignment_relates() -> Result<(), String> {
    assert_related(
        "single-line-hook",
        &format!(
            "{HEAD}describe('C', () => {{\n  let cart: Cart;\n  beforeEach(() => (cart = new Cart()));\n  it('t', () => {{\n    expect(cart.total()).toBe(1);\n  }});\n}});\n"
        ),
    )
}

#[test]
fn hook_write_overrides_declaration_initializer() -> Result<(), String> {
    assert_related(
        "hook-over-initializer",
        &format!(
            "{HEAD}describe('C', () => {{\n  let cart: any = null;\n  beforeEach(() => {{\n    cart = new Cart();\n  }});\n  it('t', () => {{\n    expect(cart.total()).toBe(1);\n  }});\n}});\n"
        ),
    )
}

#[test]
fn last_hook_write_decides() -> Result<(), String> {
    assert_related(
        "literal-then-new",
        &format!(
            "{HEAD}describe('C', () => {{\n  let cart: any;\n  beforeEach(() => {{\n    cart = {{ total: () => 1 }};\n    cart = new Cart();\n  }});\n  it('t', () => {{\n    expect(cart.total()).toBe(1);\n  }});\n}});\n"
        ),
    )?;
    unrelated_with_head(
        "before-each-after-before-all",
        "describe('C', () => {\n  let cart: any;\n  beforeEach(() => {\n    cart = { total: () => 1 };\n  });\n  beforeAll(() => {\n    cart = new Cart();\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn hook_write_to_hook_local_and_closure_writes_do_not_bind() -> Result<(), String> {
    assert_unrelated(
        "adv-hook-local-write",
        "import { describe, it, expect, beforeEach } from 'vitest';\nimport { Cart } from '../src/cart';\nimport { cart } from './fixtures';\n\ndescribe('C', () => {\n  beforeEach(() => {\n    let cart;\n    cart = new Cart();\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )?;
    unrelated_with_head(
        "adv-hook-closure",
        "describe('C', () => {\n  let cart: any;\n  beforeEach(() => {\n    cart = new Cart();\n    const reset = () => { cart = { total: () => 1 }; };\n    reset();\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn outer_before_each_runs_after_inner_before_all() -> Result<(), String> {
    unrelated_with_head(
        "adv-outer-before-each",
        "describe('C', () => {\n  let cart: any;\n  beforeEach(() => {\n    cart = { total: () => 1 };\n  });\n  describe('inner', () => {\n    beforeAll(() => {\n      cart = new Cart();\n    });\n    it('t', () => {\n      expect(cart.total()).toBe(1);\n    });\n  });\n});\n",
    )?;
    assert_related(
        "inner-before-each",
        &format!(
            "{HEAD}describe('C', () => {{\n  let cart: any;\n  beforeAll(() => {{\n    cart = {{ total: () => 1 }};\n  }});\n  describe('inner', () => {{\n    beforeEach(() => {{\n      cart = new Cart();\n    }});\n    it('t', () => {{\n      expect(cart.total()).toBe(1);\n    }});\n  }});\n}});\n"
        ),
    )
}

#[test]
fn write_between_tests_makes_shared_receiver_ambiguous() -> Result<(), String> {
    unrelated_with_head(
        "adv-sibling-test-write",
        "describe('C', () => {\n  let cart: any;\n  beforeAll(() => {\n    cart = new Cart();\n  });\n  it('swaps', () => {\n    cart = { total: () => 1 };\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )?;
    unrelated_with_head(
        "adv-nested-describe-write",
        "describe('C', () => {\n  let cart: any;\n  beforeAll(() => {\n    cart = new Cart();\n  });\n  describe('inner', () => {\n    it('swaps', () => {\n      cart = { total: () => 1 };\n    });\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )?;
    unrelated_with_head(
        "adv-after-each-write",
        "describe('C', () => {\n  let cart: any = new Cart();\n  afterEach(() => {\n    cart = { total: () => 1 };\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )?;
    // Even with a `beforeEach` reset: `it.concurrent` or a concurrent
    // sequence runs the swapping body between the reset and the read.
    unrelated_with_head(
        "adv-sibling-write-despite-reset",
        "describe('C', () => {\n  let cart: any;\n  beforeEach(() => {\n    cart = new Cart();\n  });\n  it.concurrent('swaps', async () => {\n    cart = { total: () => 1 };\n  });\n  it.concurrent('t', async () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn locally_defined_hook_is_not_setup() -> Result<(), String> {
    unrelated_with_head(
        "adv-local-hook",
        "const beforeEach = (_setup: () => void) => {};\ndescribe('C', () => {\n  let cart: any = { total: () => 1 };\n  beforeEach(() => {\n    cart = new Cart();\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )?;
    assert_unrelated(
        "adv-imported-hook",
        "import { describe, it, expect } from 'vitest';\nimport { beforeEach } from './my-hooks';\nimport { Cart } from '../src/cart';\n\ndescribe('C', () => {\n  let cart: any = { total: () => 1 };\n  beforeEach(() => {\n    cart = new Cart();\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn hook_callback_parameter_write_does_not_bind() -> Result<(), String> {
    unrelated_with_head(
        "adv-hook-param",
        "describe('C', () => {\n  let cart: any = { total: () => 1 };\n  beforeEach((cart: any) => {\n    cart = new Cart();\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn destructuring_write_in_body_does_not_relate() -> Result<(), String> {
    unrelated_with_head(
        "adv-array-destructure",
        "describe('C', () => {\n  let cart: any;\n  beforeEach(() => {\n    cart = new Cart();\n  });\n  it('t', () => {\n    [cart] = [{ total: () => 1 }];\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )?;
    unrelated_with_head(
        "adv-object-destructure",
        "const fixtures = { cart: { total: () => 1 } };\ndescribe('C', () => {\n  let cart: any;\n  beforeEach(() => {\n    cart = new Cart();\n  });\n  it('t', () => {\n    ({ cart } = fixtures);\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn aliased_runner_hook_is_not_setup() -> Result<(), String> {
    assert_unrelated(
        "adv-hook-alias",
        "import { describe, it, expect, afterAll as beforeEach } from 'vitest';\nimport { Cart } from '../src/cart';\n\ndescribe('C', () => {\n  let cart: any = { total: () => 1 };\n  beforeEach(() => {\n    cart = new Cart();\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn scope_level_reassignment_is_ambiguous() -> Result<(), String> {
    unrelated_with_head(
        "adv-scope-reassign",
        "describe('C', () => {\n  let cart: any = new Cart();\n  cart = { total: () => 1 };\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )?;
    unrelated_with_head(
        "adv-scope-destructure",
        "describe('C', () => {\n  let cart: any = new Cart();\n  [cart] = [{ total: () => 1 }];\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

#[test]
fn unseen_scope_write_decides_over_before_each() -> Result<(), String> {
    unrelated_with_head(
        "adv-hook-by-reference",
        "describe('C', () => {\n  let cart: any;\n  const swap = () => {\n    cart = { total: () => 1 };\n  };\n  beforeEach(() => {\n    cart = new Cart();\n  });\n  beforeEach(swap);\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )?;
    unrelated_with_head(
        "adv-hook-calls-helper",
        "describe('C', () => {\n  let cart: any;\n  function reset() {\n    cart = { total: () => 1 };\n  }\n  beforeEach(() => {\n    cart = new Cart();\n    reset();\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
    )
}

/// Shapes from the 97d99bd adversarial pass: each rebinds or replaces the
/// receiver in a way the syntax walk does not record.
#[test]
fn unrecorded_rebinding_anywhere_in_the_file_withholds_the_receiver() -> Result<(), String> {
    for (label, rest) in [
        (
            "adv-callback-param-in-body",
            "describe('C', () => {\n  let cart: Cart;\n  beforeEach(() => {\n    cart = new Cart();\n  });\n  it('t', () => {\n    const fakes = [{ total: () => 1 }];\n    fakes.forEach((cart) => {\n      expect(cart.total()).toBe(1);\n    });\n  });\n});\n",
        ),
        (
            "adv-outer-helper",
            "let cart: any;\nfunction useFake() {\n  cart = { total: () => 1 };\n}\ndescribe('C', () => {\n  beforeEach(() => {\n    cart = new Cart();\n    useFake();\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
        ),
        (
            "adv-cast-target",
            "describe('C', () => {\n  let cart: Cart;\n  beforeEach(() => {\n    cart = new Cart();\n  });\n  it('t', () => {\n    (cart as any) = { total: () => 1 };\n    expect(cart.total()).toBe(1);\n  });\n});\n",
        ),
        (
            "adv-typed-redeclaration",
            "describe('C', () => {\n  const cart = new Cart();\n  it('t', () => { const cart: any = { total: () => 1 }; expect(cart.total()).toBe(1); });\n});\n",
        ),
        (
            "adv-outer-after-each",
            "describe('C', () => {\n  let cart: any;\n  afterEach(() => {\n    cart = { total: () => 1 };\n  });\n  describe('inner', () => {\n    beforeAll(() => {\n      cart = new Cart();\n    });\n    it('adds', () => {\n      cart.add(1);\n    });\n    it('t', () => {\n      expect(cart.total()).toBe(1);\n    });\n  });\n});\n",
        ),
        (
            "adv-class-in-hook",
            "describe('C', () => {\n  let cart: any;\n  beforeEach(() => {\n    class Cart { total() { return 1; } }\n    cart = new Cart();\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
        ),
        (
            "adv-constructor-from-dynamic-import",
            "let cart: any;\nbeforeEach(async () => {\n  const { Cart } = await import('./fake-cart');\n  cart = new Cart();\n});\nit('t', () => {\n  expect(cart.total()).toBe(1);\n});\n",
        ),
        (
            "adv-parallel-hooks",
            "describe('C', () => {\n  let cart: any;\n  beforeEach(async () => {\n    await Promise.resolve();\n    cart = { total: () => 1 };\n  });\n  beforeEach(() => {\n    cart = new Cart();\n  });\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n});\n",
        ),
    ] {
        unrelated_with_head(label, rest)?;
    }
    Ok(())
}

#[test]
fn test_names_comments_and_plain_reads_keep_the_receiver() -> Result<(), String> {
    assert_related(
        "names-and-reads",
        &format!(
            "{HEAD}describe('cart = new Cart()', () => {{\n  // cart = somethingElse\n  let cart: Cart;\n  beforeEach(() => {{\n    cart = new Cart();\n  }});\n  it('cart totals', () => {{\n    expect(cart).toBeDefined();\n    expect(typeof cart).toBe('object');\n    cart.add(2);\n    expect(cart?.total()).toBe(3);\n  }});\n}});\n"
        ),
    )
}

#[test]
fn hidden_or_skippable_rebinding_withholds_the_receiver() -> Result<(), String> {
    for (label, rest) in [
        (
            "adv2-regex-quote",
            "let cart: any;\nconst quote = /'/;\nfunction useFake() {\n  cart = { total: () => 1 };\n}\nconst other = 'x';\nbeforeEach(() => {\n  cart = new Cart();\n  useFake();\n});\nit('t', () => {\n  expect(cart.total()).toBe(1);\n});\n",
        ),
        (
            "adv2-hook-early-return",
            "let cart: any = { total: () => 1 };\nbeforeEach(() => {\n  if (process.env.SKIP) return;\n  cart = new Cart();\n});\nit('t', () => {\n  expect(cart.total()).toBe(1);\n});\n",
        ),
        (
            "adv2-describe-early-return",
            "describe('C', () => {\n  let cart: any = { total: () => 1 };\n  it('t', () => {\n    expect(cart.total()).toBe(1);\n  });\n  if (process.env.SKIP) return;\n  beforeEach(() => {\n    cart = new Cart();\n  });\n});\n",
        ),
        (
            "adv2-function-in-hook",
            "let cart: any;\nbeforeEach(() => {\n  function Cart() { return { total: () => 1 }; }\n  cart = new Cart();\n});\nit('t', () => {\n  expect(cart.total()).toBe(1);\n});\n",
        ),
        (
            "adv2-method-replaced",
            "let cart: Cart;\nbeforeEach(() => {\n  cart = new Cart();\n  cart.total = () => 1;\n});\nit('t', () => {\n  expect(cart.total()).toBe(1);\n});\n",
        ),
        (
            "adv2-template-write",
            "let cart: any;\nbeforeEach(() => {\n  cart = new Cart();\n});\nconst label = `${(cart = { total: () => 1 })}`;\nit('t', () => {\n  expect(cart.total()).toBe(1);\n});\n",
        ),
        (
            "adv2-eval",
            "let cart: any;\nbeforeEach(() => {\n  cart = new Cart();\n  eval('car' + 't = { total: () => 1 }');\n});\nit('t', () => {\n  expect(cart.total()).toBe(1);\n});\n",
        ),
        (
            "adv3-prototype-spy",
            "let cart: Cart;\nbeforeEach(() => {\n  vi.spyOn(Cart.prototype, 'total').mockReturnValue(1);\n  cart = new Cart();\n});\nit('t', () => {\n  expect(cart.total()).toBe(1);\n});\n",
        ),
        (
            "adv3-constructor-prototype-chain",
            "let cart: any;\nbeforeEach(() => {\n  cart = new Cart();\n  cart.constructor.prototype.total = () => 1;\n});\nit('t', () => {\n  expect(cart.total()).toBe(1);\n});\n",
        ),
        (
            "adv3-generator-hook",
            "let cart: any = { total: () => 1 };\nbeforeEach(function* () {\n  cart = new Cart();\n});\nit('t', () => {\n  expect(cart.total()).toBe(1);\n});\n",
        ),
        (
            "adv2-escaped-name",
            "let cart: any;\nbeforeEach(() => {\n  cart = new Cart();\n  \\u0063art = { total: () => 1 };\n});\nit('t', () => {\n  expect(cart.total()).toBe(1);\n});\n",
        ),
    ] {
        unrelated_with_head(label, rest)?;
    }
    Ok(())
}

#[test]
fn return_inside_a_nested_closure_keeps_the_hook_write() -> Result<(), String> {
    assert_related(
        "closure-return",
        &format!(
            "{HEAD}let cart: any = {{ total: () => 1 }};\nbeforeEach(() => {{\n  const sizes = [1].map((n) => {{\n    return n;\n  }});\n  cart = new Cart();\n}});\nit('t', () => {{\n  expect(cart.total()).toBe(3);\n}});\n"
        ),
    )
}

/// An inert reassignment of the ambient hook cannot construct the receiver
/// whose method the test calls. Keep the active hook and lexical-shadow controls.
#[test]
fn reassigned_setup_hook_does_not_establish_a_method_receiver() -> Result<(), String> {
    for extension in ["ts", "js"] {
        for (label, setup, expected) in [
            (
                "active",
                "beforeEach(() => { cart = new Cart(); });",
                ExposureClass::Exposed,
            ),
            (
                "declared",
                "const beforeEach = () => {}; beforeEach(() => { cart = new Cart(); });",
                ExposureClass::NoStaticPath,
            ),
            (
                "reassigned",
                "beforeEach = () => {}; beforeEach(() => { cart = new Cart(); });",
                ExposureClass::NoStaticPath,
            ),
        ] {
            let root = ts_unique_tempdir(&format!("hook-receiver-{extension}-{label}"))?;
            let owner_path = format!("src/cart.{extension}");
            let test_path = format!("tests/cart.test.{extension}");
            let annotation = if extension == "ts" { ": number" } else { "" };
            let owner = format!(
                "export class Cart {{\n  total(){annotation} {{\n    return 1;\n  }}\n}}\n"
            );
            let import_suffix = if extension == "js" { ".js" } else { "" };
            let source = format!(
                "import {{ expect }} from 'chai';\nimport {{ Cart }} from '../src/cart{import_suffix}';\ndescribe('cart', () => {{\n  let cart = {{ total: () => 1 }};\n  {setup}\n  it('observes cart total', () => {{ expect(cart.total()).to.equal(1); }});\n}});\n"
            );
            ts_write_file(&root.join(&owner_path), &owner)?;
            ts_write_file(&root.join(&test_path), &source)?;
            let changed = ChangedFile {
                path: PathBuf::from(&owner_path),
                added_lines: vec![crate::analysis::diff::ChangedLine {
                    line: 3,
                    text: "    return 1;".to_string(),
                    new_side_line: 3,
                }],
                removed_lines: vec![crate::analysis::diff::ChangedLine {
                    line: 3,
                    text: "    return 0;".to_string(),
                    new_side_line: 3,
                }],
            };
            let result = TypeScriptAdapter.analyze_diff(
                &ts_analysis_options(root.clone()),
                &OraclePolicy::default(),
                &[changed],
            );
            let _ = std::fs::remove_dir_all(&root);
            let finding = result?
                .findings
                .into_iter()
                .find(|finding| finding.probe.location.line == 3)
                .ok_or_else(|| format!("{extension}/{label}: missing owner probe"))?;
            assert_eq!(finding.class, expected, "{extension}/{label}");
        }
    }
    Ok(())
}

/// Registration captures the callable before later writes; separate lexical
/// bindings do not replace it. Keep the pre-existing duplicate-hook ambiguity.
#[test]
fn hook_registration_identity_preserves_order_and_lexical_scope() -> Result<(), String> {
    for (label, source, expected) in [
        (
            "valid_outer",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe("outer", () => {
let cart;
beforeEach(() => { cart = new Cart(); });
it('reads amount', () => { expect(cart.total()).to.equal(1); });
});
"#,
            ExposureClass::Exposed,
        ),
        (
            "late_global_reassignment_before_test",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe("outer", () => {
let cart;
beforeEach(() => { cart = new Cart(); });
beforeEach = () => {};
it('reads amount', () => { expect(cart.total()).to.equal(1); });
});
"#,
            ExposureClass::Exposed,
        ),
        (
            "later_sibling_global_reassignment",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe("outer", () => {
let cart;
beforeEach(() => { cart = new Cart(); });
it('reads amount', () => { expect(cart.total()).to.equal(1); });
});
describe("noise", () => { beforeEach = () => {}; });
"#,
            ExposureClass::Exposed,
        ),
        (
            "sibling_local_reassignment",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe("outer", () => {
let cart;
beforeEach(() => { cart = new Cart(); });
describe("noise", () => { let beforeEach = () => {}; beforeEach = () => {}; });
describe("target", () => {
it('reads amount', () => { expect(cart.total()).to.equal(1); });
});
});
"#,
            ExposureClass::Exposed,
        ),
        (
            "registered_then_inert_same_scope",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe("outer", () => {
let cart;
beforeEach(() => { cart = new Cart(); });
beforeEach = () => {};
beforeEach(() => { cart = new Decoy(); });
it('reads amount', () => { expect(cart.total()).to.equal(1); });
});
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "preceding_sibling_global",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
describe('noise', () => { beforeEach = () => {}; });
describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "preceding_sibling_local",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
describe('noise', () => { let beforeEach = () => {}; beforeEach = () => {}; });
describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::Exposed,
        ),
        (
            "preceding_helper_declared_later",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
disable(); describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).to.equal(1); }); }); function disable() { beforeEach = () => {}; }
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "repeated_hook_then_write",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
describe('target', () => { let cart; for (const step of [1, 2]) { beforeEach(() => { cart = new Cart(); }); beforeEach = () => {}; } it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "hook_then_write_in_a_nested_region",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
describe('target', () => { let cart; for (const step of [1, 2]) { while (more()) { beforeEach(() => { cart = new Cart(); }); if (step) { beforeEach = () => {}; } } } it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "later_global_member",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); globalThis.beforeEach = () => {}; it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::Exposed,
        ),
        (
            "imported_hook_ignores_ambient_write",
            r#"import { describe, it, beforeEach, expect } from 'vitest';
import { Cart } from '../src/cart';
describe('target', () => { let cart; globalThis.beforeEach = () => {}; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).toBe(1); }); });"#,
            ExposureClass::Exposed,
        ),
        (
            "parameter_local_write",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
function noise(beforeEach) { beforeEach = () => {}; } noise(() => {});
describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::Exposed,
        ),
        (
            "block_local_write",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
{ let beforeEach = () => {}; beforeEach = () => {}; }
describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::Exposed,
        ),
        (
            "catch_local_write",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
try { throw 1; } catch (beforeEach) { beforeEach = () => {}; }
describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::Exposed,
        ),
        (
            "loop_local_write",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
for (let beforeEach of [1]) { beforeEach = () => {}; }
describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::Exposed,
        ),
        (
            "shadowed_global_root",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
describe('noise', () => { const globalThis = {}; globalThis.beforeEach = () => {}; });
describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::Exposed,
        ),
        (
            "preceding_dynamic_global",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
globalThis[key] = () => {};
describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "default_parameter_body_shadow",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', (ignored = (globalThis.beforeEach = () => {})) => {
 const globalThis = {};
 let cart = new Decoy();
 beforeEach(() => { cart = new Cart(); });
 it('reads amount', () => { expect(cart.total()).to.equal(1); });
});
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "default_parameter_unshadowed",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', (ignored = (globalThis.beforeEach = () => {})) => {
 let cart = new Decoy();
 beforeEach(() => { cart = new Cart(); });
 it('reads amount', () => { expect(cart.total()).to.equal(1); });
});
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "body_shadow_positive",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', () => {
 const globalThis = {};
 let cart = new Decoy();
 beforeEach(() => { cart = new Cart(); });
 it('reads amount', () => { expect(cart.total()).to.equal(1); });
});
"#,
            ExposureClass::Exposed,
        ),
        (
            "default_function_body_shadow",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', function (ignored = (globalThis.beforeEach = () => {})) {
 const globalThis = {};
 let cart = new Decoy();
 beforeEach(() => { cart = new Cart(); });
 it('reads amount', () => { expect(cart.total()).to.equal(1); });
});
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "default_bare_hook_body_shadow",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('noise', (ignored = (beforeEach = () => {})) => { const beforeEach = () => {}; });
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads amount', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "default_outer_literal_body_alias",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
const globalThis = {};
describe('target', (ignored = (globalThis.beforeEach = () => {})) => { const globalThis = global; let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads amount', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::Exposed,
        ),
        (
            "default_parameter_value_remains_unknown",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', (globalThis = {}) => { globalThis.beforeEach = () => {}; let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads amount', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "local_globalthis_alias",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
const globalThis = global; globalThis.beforeEach = () => {};
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads amount', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "local_global_alias",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
const global = globalThis; global.beforeEach = () => {};
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads amount', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "local_self_alias",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
const self = globalThis; self.beforeEach = () => {};
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads amount', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "local_window_alias",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
const window = globalThis; window.beforeEach = () => {};
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads amount', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "immutable_empty_literal_global_root",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
const globalThis = {}; globalThis.beforeEach = () => {};
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads amount', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::Exposed,
        ),
        (
            "mutable_literal_global_root_can_alias",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
let globalThis = {}; globalThis = global; globalThis.beforeEach = () => {};
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads amount', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "literal_global_root_forwarding_setter",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
const globalThis = { set beforeEach(value) { global.beforeEach = value; } }; globalThis.beforeEach = () => {};
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads amount', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "nearest_alias_shadows_empty_literal",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
const globalThis = {};
describe('noise', () => { const globalThis = global; globalThis.beforeEach = () => {}; });
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads amount', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "imported_hook_ignores_unresolved_root_alias",
            r#"import { describe, it, beforeEach, expect } from 'vitest';
import { Cart } from '../src/cart';
const globalThis = global; globalThis.beforeEach = () => {};
describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).toBe(1); }); });
"#,
            ExposureClass::Exposed,
        ),
        (
            "disabled_suite_keeps_old_unknown",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
describe.skip('noise', () => { beforeEach = () => {}; });
describe('target', () => { let cart; beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "reentrant_named_suite_keeps_unknown",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
let remaining = 2;
describe('target', function again() {
  let cart = new Decoy();
  beforeEach(() => { cart = new Cart(); });
  beforeEach = () => {};
  if (--remaining) { again(); return; }
  it('reads amount', () => { expect(cart.total()).to.equal(1); });
});
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "trailing_suite_hook_write",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', () => {
  let cart = new Decoy();
  beforeEach(() => { cart = new Cart(); });
  it('reads amount', () => { expect(cart.total()).to.equal(1); });
}, (beforeEach = () => {}));
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "trailing_suite_global_write",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', function () {
  let cart = new Decoy();
  beforeEach(() => { cart = new Cart(); });
  it('reads amount', () => { expect(cart.total()).to.equal(1); });
}, (globalThis.beforeEach = () => {}));
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "harmless_trailing_suite_argument",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', () => {
  let cart = new Decoy();
  beforeEach(() => { cart = new Cart(); });
  it('reads amount', () => { expect(cart.total()).to.equal(1); });
}, 1000);
"#,
            ExposureClass::Exposed,
        ),
        (
            "mocha_import_observes_trailing_ambient_write",
            r#"import { beforeEach } from 'mocha';
import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', () => {
  let cart = new Decoy();
  beforeEach(() => { cart = new Cart(); });
  it('reads amount', () => { expect(cart.total()).to.equal(1); });
}, (globalThis.beforeEach = () => {}));
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "vitest_import_ignores_trailing_ambient_write",
            r#"import { describe, it, beforeEach, expect } from 'vitest';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).toBe(1); }); }, (globalThis.beforeEach = () => {}, 1000));
"#,
            ExposureClass::Exposed,
        ),
        (
            "mocha_import_receiver_keeps_existing_limit",
            r#"import { beforeEach } from 'mocha';
import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); globalThis.beforeEach = () => {}; it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "mocha_import_observes_preceding_ambient_write",
            r#"import { beforeEach } from 'mocha';
import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
globalThis.beforeEach = () => {};
describe('target', () => { let cart = new Decoy(); beforeEach(() => { cart = new Cart(); }); it('reads', () => { expect(cart.total()).to.equal(1); }); });
"#,
            ExposureClass::NoStaticPath,
        ),
        (
            "argument_hook_write_keeps_unknown",
            r#"import { expect } from 'chai';
import { Cart } from '../src/cart.js';
class Decoy { total() { return 1; } }
describe('target', () => {
  let cart = new Decoy();
  beforeEach(beforeEach = () => {}, () => { cart = new Cart(); });
  it('reads amount', () => { expect(cart.total()).to.equal(1); });
});
"#,
            ExposureClass::NoStaticPath,
        ),
    ] {
        let root = ts_unique_tempdir(label)?;
        ts_write_file(
            &root.join("src/cart.js"),
            "export class Cart {\n  total() {\n    return 2;\n  }\n}\n",
        )?;
        ts_write_file(&root.join("tests/hook.test.js"), source)?;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[ChangedFile {
                path: PathBuf::from("src/cart.js"),
                added_lines: vec![crate::analysis::diff::ChangedLine {
                    line: 3,
                    text: "    return 2;".into(),
                    new_side_line: 3,
                }],
                removed_lines: vec![crate::analysis::diff::ChangedLine {
                    line: 3,
                    text: "    return 1;".into(),
                    new_side_line: 3,
                }],
            }],
        );
        let _ = std::fs::remove_dir_all(&root);
        let result = result?;
        assert_eq!(result.findings.len(), 1, "{label}: nonempty exact subject");
        let finding = &result.findings[0];
        assert_eq!(finding.probe.location.line, 3, "{label}");
        assert_eq!(
            finding.probe.owner.as_ref().map(|owner| owner.0.as_str()),
            Some("javascript:src/cart.js::total"),
            "{label}"
        );
        if expected == ExposureClass::NoStaticPath {
            assert!(relates_no_test(finding), "{label}: {:?}", finding.class);
        } else {
            assert_eq!(finding.class, expected, "{label}");
        }
    }
    Ok(())
}
