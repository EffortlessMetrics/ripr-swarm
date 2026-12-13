# Fixture: typescript_rtl_screen_query_joined_text

Spec: RIPR-SPEC-0243

Additional contract: #17571 (CodeRabbit on #18729).

## Given

A React component renders `<span>9+{" items"}</span>` beside
`<span>9{"+"}</span>`, and the edit changes the first `9+` to `10+`. The
test renders `<Badge n={10} />` and asserts `screen.getByText("9+")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, never `exposed`. Testing Library matches an
element's own text nodes joined: the first span reads `9+ items` and never
matches, while the second joins `9` and `+` into `9+` on both sides of the
edit. A real `vitest run` (jsdom) passes on the old and the new source. An
owner that joins text from more than one piece withholds the credit. The
honesty corpus independently rejects promotion to `exposed`.

## Must Not

- Read a JSX text fragment as an element's whole text.
- Infer a runtime mutation result from static evidence.
