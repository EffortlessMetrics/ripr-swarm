# Fixture: typescript_effect_state_observer_local

Spec: RIPR-SPEC-0098

Additional contract: #17392.

## Given

The same owner and change as `typescript_effect_owner_return_local`. The test
calls `day(0)`, binds the module-level `log` to a local and asserts the local
exactly: `const entries = log; expect(entries).toEqual(["b"]);`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The side-effect finding may be `exposed`: the local holds the effect's state,
not the owner's return value. This is the positive control for
`typescript_effect_owner_return_local`.

## Must Not

- Treat every bare local as the owner's return value.
- Infer a runtime mutation result from static evidence.
