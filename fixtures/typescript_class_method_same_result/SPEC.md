# Fixture: typescript_class_method_same_result

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21435.

## Given

`Order.fee` in `src/m.ts` changes from `this.quantity * 2` to
`this.quantity * 3`.
The only test makes an order of zero items.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed` and names an object that tells the versions
apart: both give `0` for `new Order(0)` (RIPR-SPEC-0243, a change the tested
inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is re-blessed.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:d0f82cd5 -> weakly_exposed
```

## Must Not

- Credit a method call that gives the same result on both versions.
- Infer a runtime mutation result from static evidence.
