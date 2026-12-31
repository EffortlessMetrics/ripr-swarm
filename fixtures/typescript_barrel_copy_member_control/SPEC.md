# Fixture: typescript_barrel_copy_member_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21242.

## Given

`pick(x, enabled)` in `src/m.ts` is the one-line arrow function
`x > 5 && enabled`; the change makes the bound `x >= 5`. Its own test asserts
`expect(pick(5, false)).toBe(false)`, which passes on both versions. `src/toolkit.ts` copies every function of the package onto one
object with `Object.assign(toolkit, compat)`, and `src/index.ts` exports that
object as its default.

`src/toolkit.test.ts` calls `_.pick(5, true)` on the default export and
expects `false`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: another test may run `pick` through the copied
object, and here it fails after the change. Positive control for
`typescript_barrel_copy_other_name`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:40457a73 -> exposed
```

## Must Not

- Withdraw credit when a test calls the function on the copied object.
- Infer a runtime mutation result from static evidence.
