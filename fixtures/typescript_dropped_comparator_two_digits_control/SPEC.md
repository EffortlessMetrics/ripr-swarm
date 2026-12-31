# Fixture: typescript_dropped_comparator_two_digits_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22944.

## Given

`order` in `src/order.ts` drops its comparator, so numbers are sorted as text.
The only test orders 10 and 9 and expects them as text.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the old version returns 9 before 10.

The honesty corpus keeps this control credited.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_order.ts:typescript_preview:b70d3997 -> exposed
```

## Must Not

- Withdraw credit from a test that tells the two orders apart.
- Infer a runtime mutation result from static evidence.
