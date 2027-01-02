# Fixture: typescript_added_alternative_inactive_input

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20427.

## Given

`f(s)` in `src/m.ts` returns `["a", "b"].includes(s)`; the change adds `"c"` to the
list.
The only related test asserts `expect(f("abc")).toBe(false)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: `"abc"` contains the new element and is not
equal to it, so the old and the changed
function return the same value for the tested input (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:5570fed8 -> weakly_exposed
```

## Must Not

- Credit an input that only contains the text of the new alternative.
- Infer a runtime mutation result from static evidence.
