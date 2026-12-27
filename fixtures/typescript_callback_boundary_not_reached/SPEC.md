# Fixture: typescript_callback_boundary_not_reached

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21000.

## Given

`f(s)` in `src/m.ts` passes a callback to `s.replace` that uppercases a match when
`m.length + offset >= all.length`; the change makes the comparison `>`.
The only related test asserts `expect(f("a1")).toBe("a1")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: the match in `"a1"` ends before the
text does, so the old and the changed
function return the same value for the tested input (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:a08ad7a6 -> weakly_exposed
```

## Must Not

- Credit an input that stays away from the boundary in the callback.
- Infer a runtime mutation result from static evidence.
