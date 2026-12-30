# Fixture: typescript_returned_helper_needed_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21242.

## Given

`joinLists` in `src/m.ts` replaces two lines by one: the local is gone, and the
joined list goes through `uniqueWith(.., same)`. No single old line can stand in
the new function.
The only test joins two lists that share a value.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The findings on the changed return are `exposed`: without the call the
shared value would come back twice (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently requires that credit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:958e1885 -> exposed
probe:src_m.ts:typescript_preview:d366512a -> exposed
```

## Must Not

- Withdraw credit from a test that needs the call.
- Infer a runtime mutation result from static evidence.
