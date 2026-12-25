# Fixture: typescript_rounded_read_hides_change

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20317.

## Given

`tax(amount)` in `src/m.ts` returns `amount * 0.2`; the change makes it return
`amount * 0.21`. The only related test asserts
`expect(Math.round(tax(10))).toBe(2)`. `tax(10)` is `2` before the change and
`2.1` after it, and both round to `2`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: the exact assertion reads the result through
a rounding that gives the same value for the old and the changed code on its
literal input (RIPR-SPEC-0243, a read that hides the changed result).

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:c90b3b6b -> weakly_exposed
```

## Must Not

- Credit an exact assertion whose rounded read is the same on both versions.
- Infer a runtime mutation result from static evidence.
