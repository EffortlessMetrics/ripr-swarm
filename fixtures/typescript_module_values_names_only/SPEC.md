# Fixture: typescript_module_values_names_only

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23164.

## Given

`pick(x, enabled)` in `src/m.ts` is the one-line arrow function
`x > 5 && enabled`; the change makes the bound `x >= 5`. Its own test asserts
`expect(pick(5, false)).toBe(false)`, which passes on both versions.
`src/index.ts` exports `pick` and `positive`.

`src/index.test.ts` loads the whole index. It counts `Object.values(lib)`, asks
for the type of each member, and runs each one with 5 but only checks that
something comes back.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: no use of `Object.values(lib)` or
`Object.entries(lib)` checks what `pick` returns, so the only test that does is
the one that passes either way.

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:62c6f1d2 -> weakly_exposed
```

## Must Not

- Keep credit for a list of the functions whose results nobody checks.
- Infer a runtime mutation result from static evidence.
