# Fixture: typescript_ref_write_read

Spec: RIPR-SPEC-0246

Additional contract: rule 13b, #21299.

## Given

A Vue composable returns `{ sidebar, toggle }`. The changed line deletes
`sidebar.value = value` from `toggle`. One test calls `toggle` and then asserts
`sidebar`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One test reads `sidebar` after `toggle` ran, so its exact assertion differs on
the two versions. The finding stays `exposed`.

## Must Not

- Withdraw credit from a test that reads the ref after the write.
- Infer a runtime mutation result from static evidence.
