# Fixture: typescript_module_loop_cast_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23066.

## Given

`pick(x, enabled)` in `src/m.ts` is the one-line arrow function
`x > 5 && enabled`; the change makes the bound `x >= 5`. Its own test asserts
`expect(pick(5, false)).toBe(false)`, which passes on both versions.
`src/index.ts` exports `pick` and `positive`.

`src/index.test.ts` loads the whole index and calls each function,
`(lib as any)[key]`, with `5` in a loop over `Object.keys(lib)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the loop runs `pick` without writing its name, and
here it tells the two versions apart. Positive control for
`typescript_module_loop_names_only`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): the test fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:62c6f1d2 -> exposed
```

## Must Not

- Withdraw credit when a loop over the module runs the function.
- Infer a runtime mutation result from static evidence.
