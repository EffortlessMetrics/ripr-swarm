# Fixture: typescript_render_credit

Spec: RIPR-SPEC-0471

Additional contract: rule 2, #17571.

## Given

A React component shows `10+` for a count above nine and the count itself
otherwise. The changed line showed `9+` before. The only test renders
`n={12}` and finds `10+`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The page shows `10+` on the new version and `9+` on the old one, so the query
finds its text on the new version only. The finding is `exposed`, and its
evidence names the test and the line of the assertion.

## Must Not

- Ask for an assertion that the test already has.
- Infer a runtime mutation result from static evidence.
