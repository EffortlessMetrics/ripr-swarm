# Fixture: typescript_ref_write_unread

Spec: RIPR-SPEC-0246

Additional contract: rule 13b, #21299.

## Given

A Vue composable returns `{ sidebar, toggle }`. The changed line deletes
`sidebar.value = value` from `toggle`. One test calls `toggle` and asserts the query. The other
reads `sidebar` and never calls `toggle`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

No test reads `sidebar` after `toggle` ran, so every exact assertion passes on
both versions. The finding is `weakly_exposed` and its missing line asks for
`sidebar` after the call to `toggle`. The honesty corpus independently rejects
promotion to `exposed`. The sibling fixture `typescript_ref_write_read` keeps
`exposed` when a test reads `sidebar` after the call.

## Must Not

- Credit a read of a ref in one test for a write that only runs in another.
- Infer a runtime mutation result from static evidence.
