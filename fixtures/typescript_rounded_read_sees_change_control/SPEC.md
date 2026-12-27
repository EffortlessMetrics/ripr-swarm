# Fixture: typescript_rounded_read_sees_change_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20317.

## Given

`tax(amount)` in `src/m.ts` returns `amount * 0.2`; the change makes it return
`amount * 0.21`. The only related test asserts
`expect(Math.round(tax(250))).toBe(50)`. `tax(250)` is `50` before the change
and `52.5` after it, which rounds to `53`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the rounded read differs between the old and the
changed code on the test's input, so the exact assertion keeps its credit.
This is the control for `typescript_rounded_read_hides_change`.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:c90b3b6b -> exposed
```

## Must Not

- Withdraw an exact assertion whose rounded read differs between the versions.
- Infer a runtime mutation result from static evidence.
