# Fixture: typescript_returned_member_read

Spec: RIPR-SPEC-0246

Additional contract: rule 13, #20694 (control).

## Given

The same hook and change as `typescript_returned_member_unread`. The test calls
`bump` and asserts `expect(result.current.locked).toBe(true)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The assertion reads the member the deleted call writes, so it tells the two
versions apart and the finding stays `exposed`.

## Must Not

- Withdraw credit from an assertion on the member the changed line writes.
