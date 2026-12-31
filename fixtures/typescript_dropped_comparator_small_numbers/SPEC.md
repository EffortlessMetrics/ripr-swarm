# Fixture: typescript_dropped_comparator_small_numbers

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22944.

## Given

`order` in `src/order.ts` drops its comparator, so numbers are sorted as text.
The only test orders 3, 1 and 3, which sort alike as text.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`: both versions return 1, 3, 3
(RIPR-SPEC-0243, running both versions).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_order.ts:typescript_preview:b70d3997 -> weakly_exposed
```

## Must Not

- Keep credit because the comparator gives no `0` for equal items.
- Infer a runtime mutation result from static evidence.
