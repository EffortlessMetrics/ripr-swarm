# Fixture: typescript_asserted_name_inner_result_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20323.

## Given

`fee(x)` in `src/m.ts` returns `x + 3`; the change makes it return `x + 4`.
The only related test declares `const v = 2`, then holds `fee(10)` in an inner
`v` and asserts `expect(v).toBe(13)` in the same block.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the nearest declaration of the asserted name holds
the call result. Positive control for `typescript_asserted_name_redeclared`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:6350ffa5 -> exposed
```

## Must Not

- Read the outer declaration of a name whose inner declaration holds the result.
- Infer a runtime mutation result from static evidence.
