# Fixture: typescript_rtl_screen_query_attribute_name

Spec: RIPR-SPEC-0243

Additional contract: #17571 (review 6278785043, finding 1).

## Given

A component edit from `<button>Save</button>` to
`<button aria-label="Save">Submit</button>`. The test renders `<Badge n={10} />`
and asserts `screen.getByRole("button", { name: "Save" })` with
`toBeInTheDocument()`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, never `exposed`: the `aria-label` attribute
supplies the accessible name `Save` on the new side, so the query finds the
button on both sides of the edit. A real `vitest run` of this test passes on
the old source, the new source and a mutant that empties `Submit`.
The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

## Must Not

- Credit a screen query whose literal is an attribute value on the old line,
  the new line or anywhere in the owner source.
- Infer a runtime mutation result from static evidence.
