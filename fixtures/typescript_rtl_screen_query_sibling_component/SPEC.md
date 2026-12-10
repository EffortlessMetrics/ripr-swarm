# Fixture: typescript_rtl_screen_query_sibling_component

Spec: RIPR-SPEC-0243

Additional contract: #17571 (review 6278785043, finding 2).

## Given

The same component edit as `typescript_rtl_screen_query_changed_text`
(`"9+"` becomes `"10+"`). The test renders
`<div><Badge n={3} /><Legend /></div>`, where `Legend` renders `9+`, and
asserts `screen.getByText("9+")` with `toBeInTheDocument()`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, never `exposed`: another component in the
rendered tree supplies `9+` on both sides of the edit, and `n={3}` never takes
the changed arm. A real `vitest run` of this test passes on the old source, the
new source and a mutant that empties the `"10+"` arm.
The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

## Must Not

- Credit a screen query when the `render(...)` tree holds anything besides the
  owner element and attribute-less DOM wrappers.
- Infer a runtime mutation result from static evidence.
