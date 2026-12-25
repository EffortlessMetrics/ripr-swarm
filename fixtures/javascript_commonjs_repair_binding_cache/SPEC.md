# Fixture: javascript_commonjs_repair_binding_cache

Spec: RIPR-SPEC-0087

## Given

A Jest package in CommonJS whose `applyDiscount` boundary changed from `>` to
`>=`, with one related test that asserts `expect(applyDiscount(100, 80)).toBe(90)` and
never tries the boundary.

The test file replaces the module's entry in `require.cache` before it
destructures `applyDiscount`, so the name may hold the fake.

## When

```bash
ripr check \
  --root fixtures/javascript_commonjs_repair_binding_cache/input \
  --diff fixtures/javascript_commonjs_repair_binding_cache/diff.patch
```

## Then

No repair packet is offered, and the reason names the `require` binding.

## Must Not

- Read a replaced module object as the changed function.
