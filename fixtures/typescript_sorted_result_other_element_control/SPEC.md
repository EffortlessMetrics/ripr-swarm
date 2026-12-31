# Fixture: typescript_sorted_result_other_element_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22874.

## Given

`ids` in `src/ids.ts` keeps rows whose `at` is 0.
The only test sorts the result itself and compares all of it.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the kept row is in the sorted result too.

The honesty corpus keeps this control credited.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_ids.ts:typescript_preview:b071bac5 -> exposed
```

## Must Not

- Withdraw credit from a test that sorts the result and still sees the change.
- Infer a runtime mutation result from static evidence.
