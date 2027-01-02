# Fixture: typescript_slice_bound_long_list_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20844.

## Given

`f(xs)` in `src/m.ts` returns `xs.slice(0, 3)`; the change makes it
`xs.slice(0, 2)`.
The only related test asserts `expect(f([1, 2, 3])).toEqual([1, 2, 3])`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the tested input gives another value after the
change. Positive control for
`typescript_slice_bound_short_list`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:3cb480ac -> exposed
```

## Must Not

- Withdraw credit from a list that the changed bound cuts.
- Infer a runtime mutation result from static evidence.
