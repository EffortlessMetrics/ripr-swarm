# Fixture: typescript_result_overwritten_by_test

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21124.

## Given

The change edits `result.push(a)` to `result.push(a + "!")` in `build(a)`.
The only related test overwrites the one element of the result, `got[0] = "x"`, and then asserts
`expect(got).toStrictEqual(["x"])`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding reads `weakly_exposed`: the assertion reads what the test wrote.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:ecd2d888 -> weakly_exposed
```

## Must Not

- Read a result the test rewrote as a side channel for the effect.
- Infer a runtime mutation result from static evidence.
