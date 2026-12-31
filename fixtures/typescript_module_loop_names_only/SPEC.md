# Fixture: typescript_module_loop_names_only

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23066.

## Given

`pick(x, enabled)` in `src/m.ts` is the one-line arrow function
`x > 5 && enabled`; the change makes the bound `x >= 5`. Its own test asserts
`expect(pick(5, false)).toBe(false)`, which passes on both versions.
`src/index.ts` exports `pick` and `positive`.

`src/index.test.ts` loads the whole index. Its loop over `Object.keys(lib)`
checks only that each member is a function, and it calls `lib.positive(5)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: no test of the index runs `pick`, so the only
test that does is the one that passes either way.

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:62c6f1d2 -> weakly_exposed
```

## Must Not

- Keep credit for a loop that runs none of the functions.
- Infer a runtime mutation result from static evidence.
