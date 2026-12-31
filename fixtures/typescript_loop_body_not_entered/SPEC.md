# Fixture: typescript_loop_body_not_entered

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20887.

## Given

`f(n)` in `src/m.ts` counts the rounds of `while (n > 10)`; the change makes each
round count twice.
The only related test asserts `expect(f(3)).toBe(0)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: `3` never enters the loop, so the old and the changed
function return the same value for the tested input (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:177f8e7d -> weakly_exposed
```

## Must Not

- Credit an input that never enters the changed loop body.
- Infer a runtime mutation result from static evidence.
