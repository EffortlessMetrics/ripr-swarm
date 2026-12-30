# Fixture: typescript_render_unseen

Spec: RIPR-SPEC-0471

Additional contract: rule 1, #17571.

## Given

A React component shows `(cents / 1000).toFixed(2)`. The changed line divided
by 100 before. One test renders the component with `cents={0}`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The only test renders `cents={0}`, and `0 / 100` and `0 / 1000` both show
`0.00`, so the test passes on both versions. The finding is `weakly_exposed`
and its missing line names the test and asks for props that make the two
versions differ. The honesty corpus independently rejects promotion to
`exposed`.

## Must Not

- Credit an exact assertion that both versions satisfy.
- Infer a runtime mutation result from static evidence.
