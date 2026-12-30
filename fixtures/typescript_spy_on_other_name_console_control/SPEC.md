# Fixture: typescript_spy_on_other_name_console_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22697.

## Given

`Cart.apply` in `src/cart.ts` changes from `n * 2` to `n * 3`.
The only test silences `console.log` through a `spyOn` taken out of `vi`, and
checks the exact result.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the spy is on another object.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_cart.ts:typescript_preview:f98e3196 -> exposed
```

## Must Not

- Withdraw credit from a check of the real method.
- Infer a runtime mutation result from static evidence.
