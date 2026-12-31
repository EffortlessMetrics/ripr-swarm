# Fixture: typescript_returned_helper_not_needed

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21242.

## Given

`joinLists` in `src/m.ts` changes two lines: the local gets another name, and
the result goes through `uniqueWith(all, same)`. No single old line can stand in
the new function.
The only test joins two lists without a repeated value.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding on `return uniqueWith(all, same);` is `weakly_exposed` and names the
call: `return all;` gives the same value for every tested input (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is re-blessed.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:75b46aab -> infection_unknown
probe:src_m.ts:typescript_preview:ba5bf25f -> weakly_exposed
```

## Must Not

- Credit a helper call that no tested input needs.
- Infer a runtime mutation result from static evidence.
