# Fixture: javascript_commonjs_repair_binding_rebound

Spec: RIPR-SPEC-0087

## Given

A Jest package in CommonJS whose `applyDiscount` boundary changed from `>` to
`>=`, with one related test that asserts `expect(applyDiscount(100, 80)).toBe(90)` and
never tries the boundary.

The module lists `applyDiscount` in `module.exports` and then copies another
module's `applyDiscount` over it, so the test never calls the changed one.

## When

```bash
ripr check \
  --root fixtures/javascript_commonjs_repair_binding_rebound/input \
  --diff fixtures/javascript_commonjs_repair_binding_rebound/diff.patch
```

## Then

No repair packet is offered, and the reason names the `require` binding.

## Must Not

- Offer a repair on a function the test does not call.
