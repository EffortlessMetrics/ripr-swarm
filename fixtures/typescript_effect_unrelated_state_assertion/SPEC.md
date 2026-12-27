# Fixture: typescript_effect_unrelated_state_assertion

Spec: RIPR-SPEC-0243

Additional contract: #18059.

## Given

An owner pushes to the module `log` and calls `audit(..)`, which never touches
`log`. The changed line deletes the `audit` call. The only test asserts
`expect(log).toEqual(["start"])`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The exact assertion reads state the deleted statement cannot write, so the
finding is `weakly_exposed`, not `exposed`. The honesty corpus independently
rejects promotion to `exposed`. The sibling fixture
`typescript_effect_target_state_assertion` keeps `exposed` when the changed
statement writes the asserted `log`.

## Must Not

- Credit an exact assertion on state the changed statement does not write.
- Infer a runtime mutation result from static evidence.
