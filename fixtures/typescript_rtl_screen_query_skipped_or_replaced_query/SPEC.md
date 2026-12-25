# Fixture: typescript_rtl_screen_query_skipped_or_replaced_query

Spec: RIPR-SPEC-0243

## Given

`Badge` changes the capped text from `9+` to `10+`. Three tests render
`<Badge n={10} />` and assert `9+` through a query the analyzer cannot trust:
the assertion sits inside `if (0</Name><b}/>0)` (a regex compared with 0), the destructured `getByText`
is reassigned, and a module template substitution behind a `/* } */` comment
replaces `screen.getByText`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`. A real `vitest run` (jsdom) passes all three
tests on the old and the new source. The honesty corpus independently
rejects promotion to `exposed`.

## Must Not

Read a regex or comment brace as the end of a block, or infer a runtime mutation result from static evidence.
