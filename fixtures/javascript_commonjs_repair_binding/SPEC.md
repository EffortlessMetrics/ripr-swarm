# Fixture: javascript_commonjs_repair_binding

Spec: RIPR-SPEC-0087

## Given

A Jest package in CommonJS whose `applyDiscount` boundary changed from `>` to
`>=`, with one related test that asserts `expect(applyDiscount(100, 80)).toBe(90)` and
never tries the boundary.

`module.exports = { applyDiscount }` and a top-level `const { applyDiscount } =
require('../src/discount')` give the test the changed function itself, exactly as
an ES import would.

## When

```bash
ripr check \
  --root fixtures/javascript_commonjs_repair_binding/input \
  --diff fixtures/javascript_commonjs_repair_binding/diff.patch
```

## Then

The repair packet is complete: it names the call, the weak assertion and the
verify command, as `ts_repair_packet_complete` does for the ES form.

## Must Not

- Withhold the packet with only the generic contract sentence (#20501).
