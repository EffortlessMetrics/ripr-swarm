# Fixture: typescript_effect_owner_result_local_alias

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17392.

## Given

An owner appends a string to a module-level log and returns `v + 1`. The
change alters only the appended string. The only test binds the owner's
result to a local once (`const result = day(0)`) and asserts that local
exactly.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The side-effect finding is `weakly_exposed`: the local holds the owner's
return value, which the change does not touch, exactly as
`expect(day(0)).toBe(1)` would. A local bound to the owner's call is not a
side channel for the changed effect. Found on date-fns
(`getDaysInMonth`, `setHours(0, 0, 0, 0)` -> `setHours(12, 0, 0, 0)`), where
the real vitest suite passes with the change.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Read a local initialized from the owner's own call as observing the
  owner's side effect.
- Infer a runtime mutation result from static evidence.
