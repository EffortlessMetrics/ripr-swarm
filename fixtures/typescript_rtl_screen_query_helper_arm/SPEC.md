# Fixture: typescript_rtl_screen_query_helper_arm

Spec: RIPR-SPEC-0243

Additional contract: #17571 (review 6280290294 of #18729).

## Given

The component's first arm changes from `"9+"` to `"10+"`; the other arm calls
a helper, `label(n)`, which returns `"9+"` for `n > 5`. The test renders
`<Badge n={7} />`, which skips the changed arm, and asserts
`screen.getByText("9+")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, never `exposed`. With `n={7}` the condition
`n > 9` selects the helper arm on both sides, and the helper renders the
queried text, so a real `vitest run` (jsdom) passes on the old source, the new
source and a mutant that replaces the changed literal. The credit needs the
test's literal props to select the literal's arm. The honesty corpus
independently rejects promotion to `exposed`.

## Must Not

- Credit a text query when the test's props select another arm that can render the literal.
- Infer a runtime mutation result from static evidence.
