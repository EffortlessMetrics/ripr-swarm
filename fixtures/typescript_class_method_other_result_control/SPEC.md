# Fixture: typescript_class_method_other_result_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21435.

## Given

`Order.fee` in `src/m.ts` changes from `this.quantity * 2` to
`this.quantity * 3`.
The only test makes an order of four items.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the versions give `8` and `12` for `new Order(4)`
(RIPR-SPEC-0243, a change the tested inputs cannot show).

The honesty corpus independently requires that credit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:d0f82cd5 -> exposed
```

## Must Not

- Withdraw credit from a test whose object tells the versions apart.
- Infer a runtime mutation result from static evidence.
