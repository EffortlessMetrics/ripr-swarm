# Fixture: typescript_module_values_reduce_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23164.

## Given

`pick(x, enabled)` in `src/m.ts` is the one-line arrow function
`x > 5 && enabled`; the change makes the bound `x >= 5`. Its own test asserts
`expect(pick(5, false)).toBe(false)`, which passes on both versions.
`src/index.ts` exports `pick` and `positive`.

`src/index.test.ts` loads the whole index and adds up, with `reduce` over
`Object.values(lib)`, how many of its functions accept 5.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the test runs `pick(5)`, and only the new version
accepts it. ripr does not follow `reduce`, so it keeps the credit of the direct
test rather than withdraw it.

The honesty corpus independently requires `exposed`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:62c6f1d2 -> exposed
```

## Must Not

- Withdraw credit because a use of the module could not be read.
- Infer a runtime mutation result from static evidence.
