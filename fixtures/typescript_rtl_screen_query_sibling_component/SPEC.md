# Fixture: typescript_rtl_screen_query_sibling_component

Spec: RIPR-SPEC-0243

Additional contract: #17571 (review of #18212).

## Given

The same component edit as `typescript_rtl_screen_query_changed_text`
(`"9+"` becomes `"10+"`). The test renders `<Badge n={3} />`, which takes the
`String(n)` arm, next to `<Legend />`, which renders `9+` itself, and asserts
`screen.getByText("9+")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, never `exposed`. `Legend` supplies the
queried text and `n={3}` never reaches the changed arm, so a real `vitest run`
(jsdom) passes on the old source, the new source and a mutant that empties the
`"10+"` arm. Only a render tree of the owner element and attribute-free DOM
wrappers is credited. The honesty corpus independently rejects promotion to
`exposed`.

## Must Not

- Credit a text query when another component in the rendered tree can render the literal.
- Infer a runtime mutation result from static evidence.
