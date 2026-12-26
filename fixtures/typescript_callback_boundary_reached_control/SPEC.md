# Fixture: typescript_callback_boundary_reached_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21000.

## Given

`f(s)` in `src/m.ts` passes a callback to `s.replace` that uppercases a match when
`m.length + offset >= all.length`; the change makes the comparison `>`.
The only related test asserts `expect(f("1a")).toBe("1A")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the tested input gives another value after the
change. Positive control for
`typescript_callback_boundary_not_reached`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:a08ad7a6 -> exposed
```

## Must Not

- Withdraw credit from an input on the boundary in the callback.
- Infer a runtime mutation result from static evidence.
