# Fixture: typescript_in_place_order_equal_numbers

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23103.

## Given

`order` in `src/order.ts` reverses its copy of the list where it stands
instead of sorting it. The only test
orders 1 and 1, prints the result and checks it.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`: both versions return 1, 1
(RIPR-SPEC-0243, running both versions).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_order.ts:typescript_preview:fd7820fd -> weakly_exposed
```

## Must Not

- Keep credit because the test prints the value before it checks it.
- Infer a runtime mutation result from static evidence.
