# Fixture: typescript_rtl_screen_query_changed_text

Spec: RIPR-SPEC-0243

Additional contract: #17571.

## Given

A React component returns `<span>{n > 9 ? "9+" : String(n)}</span>` and the
edit changes the capped text from `"9+"` to `"10+"`. The test renders
`<Badge n={10} />` and asserts `expect(screen.getByText("9+")).toBeInTheDocument()`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The return-value finding is `exposed` with an `exact_value` / strong oracle:
`getByText` with a string literal throws unless one element's whole text is
that literal, and the literal is the text the edit removes. A real
`vitest run` (jsdom) of this test fails with the edit applied.

## Must Not

- Credit a regex, `{ exact: false }`, `getAllBy*` or `queryBy*` query.
- Credit a literal the edit does not add or remove.
- Infer a runtime mutation result from static evidence.
