# Fixture: typescript_in_place_order_two_numbers_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23103.

## Given

`order` in `src/order.ts` reverses its copy of the list where it stands
instead of sorting it. The only test
orders 1 and 2, prints the result and expects 2 before 1.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the old version returns 1 before 2.

The honesty corpus keeps this control credited.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_order.ts:typescript_preview:fd7820fd -> exposed
```

## Must Not

- Withdraw credit from a test that tells the two orders apart.
- Infer a runtime mutation result from static evidence.
