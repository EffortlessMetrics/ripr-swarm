# Fixture: typescript_returned_helper_needed_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21242.

## Given

`joinLists` in `src/m.ts` changes two lines: the local gets another name, and
the result goes through `uniqueWith(all, same)`. No single old line can stand in
the new function.
The only test joins two lists that share a value.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding on `return uniqueWith(all, same);` is `exposed`: without the call the
shared value would come back twice (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently requires that credit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:75b46aab -> weakly_exposed
probe:src_m.ts:typescript_preview:ba5bf25f -> exposed
```

## Must Not

- Withdraw credit from a test that needs the call.
- Infer a runtime mutation result from static evidence.
