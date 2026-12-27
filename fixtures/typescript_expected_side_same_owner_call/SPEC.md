# Fixture: typescript_expected_side_same_owner_call

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20322.

## Given

`fee(x)` in `src/m.ts` returns `x + 3`; the change makes it return `x + 4`.
The only related test holds two calls `fee(1)` in locals and asserts
`expect(second).toBe(first)`. Both locals move from `4` to `5`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: both sides of the assertion are the same call of
the changed function (RIPR-SPEC-0243, an expected side built from the same
owner call).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:6350ffa5 -> weakly_exposed
```

## Must Not

- Credit an assertion whose two sides are the same call of the changed function.
- Infer a runtime mutation result from static evidence.
