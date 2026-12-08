# Fixture: typescript_effect_owner_return_local

Spec: RIPR-SPEC-0098

Additional contract: #17392.

## Given

The owner `day` pushes to a module-level `log` and returns `v + 1`. The
changed line edits the pushed value (`log.push("a")` to `log.push("b")`). The
only test binds the owner's return to a local and asserts it exactly:
`const result = day(0); expect(result).toBe(1);`. That assertion holds under
both pushed values.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The side-effect finding is `weakly_exposed`, never `exposed`, the same as the
inline `expect(day(0)).toBe(1)`. A local bound once to the owner call holds
the owner's return value, which is a different sink from the changed effect.
The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

## Must Not

- Credit an assertion on the owner's return value as an observer of a changed
  side effect.
- Infer a runtime mutation result from static evidence.
