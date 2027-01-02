# Fixture: typescript_arrow_check_helper_seen_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21528.

## Given

`fee` in `src/m.ts` changes from `quantity * 2` to
`quantity * 3`. The test file holds its check in
`const checkFee = (quantity, want) => { .. }`.
The only test calls it for zero and for four items.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the helper stands for its assertion with the inputs
each call passes, and the versions give `8` and `12` for four items
(RIPR-SPEC-0243 Rule 19).

The honesty corpus independently requires that credit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:93cdf7c7 -> exposed
```

## Must Not

- Report `no_static_path` for a test that checks through an arrow function.
- Infer a runtime mutation result from static evidence.
