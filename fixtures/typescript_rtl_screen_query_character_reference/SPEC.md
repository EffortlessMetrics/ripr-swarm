# Fixture: typescript_rtl_screen_query_character_reference

Spec: RIPR-SPEC-0243

Additional contract: #17571 (CodeRabbit on #18729).

## Given

A React component's button keeps `aria-label="Save&#32;now"` while its
visible text changes from `Save now` to `Continue`. The test renders
`<Badge n={10} />` and asserts
`screen.getByRole("button", { name: "Save now" })`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, never `exposed`. JSX decodes the character
reference, so the attribute names the button `Save now` on both sides of the
edit, although its source spelling differs from the query. A real
`vitest run` (jsdom) passes on the old source, the new source and a mutant
that empties the visible text. A character reference on either line withholds
the credit. The honesty corpus independently rejects promotion to `exposed`.

## Must Not

- Read a JSX character reference as a different text from its decoded value.
- Infer a runtime mutation result from static evidence.
