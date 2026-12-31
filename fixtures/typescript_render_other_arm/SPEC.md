# Fixture: typescript_render_other_arm

Spec: RIPR-SPEC-0471

Additional contract: rules 1 and 2, #17571.

## Given

A React component shows `10+` for a count above nine and the count itself
otherwise. The changed line showed `9+` before. The only test renders
`n={3}` and finds `3`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

Both versions show `3`, so the test passes on both. The finding is
`weakly_exposed` and asks for props that make the two versions differ.

## Must Not

- Credit a page query for text that the change does not touch.
- Infer a runtime mutation result from static evidence.
