# Fixture: typescript_loop_body_entered_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20887.

## Given

`f(n)` in `src/m.ts` counts the rounds of `while (n > 10)`; the change makes each
round count twice.
The only related test asserts `expect(f(13)).toBe(1)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the tested input gives another value after the
change. Positive control for
`typescript_loop_body_not_entered`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:177f8e7d -> exposed
```

## Must Not

- Withdraw credit from an input that enters the changed loop body.
- Infer a runtime mutation result from static evidence.
