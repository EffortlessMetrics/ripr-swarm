# Fixture: typescript_returned_member_unread

Spec: RIPR-SPEC-0246

Additional contract: rule 13, #20694.

## Given

A React hook returns `{ count, locked, bump }`. `bump` calls `setLocked(true)`
and `setCount(count + 1)`, and the hook does nothing with `locked` except
return it. The changed line deletes `setLocked(true)`. The only test calls
`bump` and asserts `expect(result.current.count).toBe(1)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The test never reads `locked`, so its exact assertion passes on both versions.
The finding is `weakly_exposed` and its missing line names `locked`. The
honesty corpus independently rejects promotion to `exposed`. The sibling
fixture `typescript_returned_member_read` keeps `exposed` when the test asserts
`locked`.

## Must Not

- Credit an exact assertion on one member of the owner's result for an edit
  that only changes another member.
- Infer a runtime mutation result from static evidence.
