# Fixture: typescript_rtl_screen_query_owner_shapes

Spec: RIPR-SPEC-0243

## Given

Nine components each change one rendered `9+` (or `Save now`) to `10+` (or
`Continue` or `Go on`), and one test per component asserts the old text with
`screen.getByText` or `screen.getByRole(..., { name })`. In each owner the
asserted text still renders after the edit: `undefined` is a local binding,
an earlier `return` renders it, a JSX prop string decodes `&#49;0` to `10`,
a sibling span joins `9` and `+`, `aria-labelledby` supplies the name,
visible spans beside an `aria-hidden` copy supply it, a helper arm renders the
text for `n={7}`, `aria-label="Save&#32;now"` decodes to the name, and the
changed `return` belongs to a callback the props skip.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

No finding is `exposed`. A real `vitest run` (jsdom) passes all nine tests
on the old and the new source. The honesty corpus independently rejects
promotion to `exposed`.

## Must Not

Credit a text query the edit cannot turn red, or infer a runtime mutation result from static evidence.
