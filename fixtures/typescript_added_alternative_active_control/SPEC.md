# Fixture: typescript_added_alternative_active_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20427.

## Given

`f(s)` in `src/m.ts` returns `["a", "b"].includes(s)`; the change adds `"c"` to the
list.
The only related test asserts `expect(f("c")).toBe(true)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the tested input gives another value after the
change. Positive control for
`typescript_added_alternative_inactive_input`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:5570fed8 -> exposed
```

## Must Not

- Withdraw credit from an input that is the new alternative.
- Infer a runtime mutation result from static evidence.
