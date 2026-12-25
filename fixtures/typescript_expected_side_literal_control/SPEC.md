# Fixture: typescript_expected_side_literal_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20322.

## Given

`fee(x)` in `src/m.ts` returns `x + 3`; the change makes it return `x + 4`.
The only related test holds the call `fee(1)` in a local and compares it with a
local that holds the literal `4`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the expected side is a written value, so the
assertion fails after the change. Positive control for
`typescript_expected_side_same_owner_call`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:6350ffa5 -> exposed
```

## Must Not

- Read an expected local that holds a literal as the owner's own result.
- Infer a runtime mutation result from static evidence.
