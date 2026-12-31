# Fixture: typescript_asserted_name_redeclared

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20323.

## Given

`fee(x)` in `src/m.ts` returns `x + 3`; the change makes it return `x + 4`.
The only related test holds `fee(10)` in `v`, then asserts `expect(v).toBe(2)`
inside `for (const v of [2])`. The asserted `v` is the loop variable.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: the asserted name is a nearer declaration with
a value the test wrote, not the call result (RIPR-SPEC-0243, an asserted name
with a nearer declaration).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:6350ffa5 -> weakly_exposed
```

## Must Not

- Credit an assertion on a loop variable that hides the call result.
- Infer a runtime mutation result from static evidence.
