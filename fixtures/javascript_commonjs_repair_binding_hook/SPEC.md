# Fixture: javascript_commonjs_repair_binding_hook

Spec: RIPR-SPEC-0087

## Given

A Jest package in CommonJS whose `applyDiscount` boundary changed from `>` to
`>=`, with one related test that asserts `expect(applyDiscount(100, 80)).toBe(90)` and
never tries the boundary.

The test takes `applyDiscount` out of `require` inside a `beforeEach`, into a
`let` that any hook may write again.

## When

```bash
ripr check \
  --root fixtures/javascript_commonjs_repair_binding_hook/input \
  --diff fixtures/javascript_commonjs_repair_binding_hook/diff.patch
```

## Then

No repair packet is offered, and the reason names the `require` binding.

## Must Not

- Credit a binding that is not one top-level `const`.
