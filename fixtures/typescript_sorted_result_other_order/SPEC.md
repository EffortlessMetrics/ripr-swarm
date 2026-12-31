# Fixture: typescript_sorted_result_other_order

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22874.

## Given

`ids` in `src/ids.ts` sorts the rows the other way round.
The only test sorts the result itself before it compares it.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`: the test gives the same value before and after the
change (RIPR-SPEC-0243, running both versions).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_ids.ts:typescript_preview:1ce79cee -> weakly_exposed
```

## Must Not

- Credit a test that puts the result in its own order for a change of that order.
- Infer a runtime mutation result from static evidence.
