# Fixture: typescript_barrel_copy_other_name

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21242.

## Given

`pick(x, enabled)` in `src/m.ts` is the one-line arrow function
`x > 5 && enabled`; the change makes the bound `x >= 5`. Its own test asserts
`expect(pick(5, false)).toBe(false)`, which passes on both versions. `src/toolkit.ts` copies every function of the package onto one
object with `Object.assign(toolkit, compat)`, and `src/index.ts` exports that
object as its default.

`src/tail.test.ts` loads the index and takes only `tail` from it.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: the test of `tail` cannot run `pick`, so the
only test that does is the one that passes either way.

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:40457a73 -> weakly_exposed
```

## Must Not

- Keep credit for a test that takes another function from the same index.
- Infer a runtime mutation result from static evidence.
