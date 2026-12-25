# Fixture: typescript_through_caller_hidden_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21401.

## Given

`clamp(n)` in `src/m.ts` doubles `n` in a local and returns 10 when
`wide > 10`; the change makes it `wide >= 8`. No test calls `clamp`.
`total(n)` returns only whether `clamp(n)` is positive, and the only test
asserts `expect(total(4)).toBe(1)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `static_unknown`: `total(4)` is 1 on both versions.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` passes before and after the change.

```expected-classes
probe:src_m.ts:typescript_preview:a6bfd4e2 -> static_unknown
```

## Must Not

- Credit an exact assertion on a caller that hides the change.
- Infer a runtime mutation result from static evidence.
