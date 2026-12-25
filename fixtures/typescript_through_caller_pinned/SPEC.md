# Fixture: typescript_through_caller_pinned

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21401.

## Given

`clamp(n)` in `src/m.ts` doubles `n` in a local and returns 10 when
`wide > 10`; the change makes it `wide >= 8`. No test calls `clamp`.
`total(n)` returns `clamp(n) + 1`, and the only test asserts
`expect(total(4)).toBe(9)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: `total(4)` is 9 before the change and 11 after it,
and the test states 9. The finding names `total`.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:a6bfd4e2 -> exposed
```

## Must Not

- Require the test to call the changed function itself.
- Infer a runtime mutation result from static evidence.
