# Fixture: typescript_arrow_class_field_owner

Spec: RIPR-SPEC-0027

## Given

- `src/cart.ts`: the exported class `Cart` writes two methods as arrow-function
  class fields, `fee` and `points`. The diff changes the comparison in both
  from `>` to `>=`.
- `src/swapped.ts`: `Swapped` has the same kind of field, `rate`, and its
  constructor assigns another function to `this.rate`. The diff changes the
  comparison in the field.
- The tests pin `new Cart().fee(50)`, call `new Cart().points(20)` without
  checking the result, and pin `rate` of a `Swapped` that was given its own
  function.

## When

```bash
cargo xtask fixtures typescript_arrow_class_field_owner
```

## Then

- The change in `fee` reads `exposed`, as it would in an ordinary method.
- The change in `points` reads `weakly_exposed`.
- The change in `rate` has no finding, and the limitation
  `typescript_owner_extraction_partial` names it.

```expected-classes
probe:src_cart.ts:typescript_preview:671e5ea0 -> exposed
probe:src_cart.ts:typescript_preview:5709b7b0 -> weakly_exposed
```

## Must Not

- Report zero findings for `cart.ts`.
- Credit the `Swapped` test to the field, whose code never runs.
- Use mutation-runtime outcome vocabulary reserved for real mutation execution.
