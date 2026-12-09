# Fixture: typescript_rtl_screen_query_other_arm

Spec: RIPR-SPEC-0243

Additional contract: #17571.

## Given

The same component edit as `typescript_rtl_screen_query_changed_text`
(`"9+"` becomes `"10+"`). The test renders `<Badge n={3} />`, which takes the
`String(n)` arm, and asserts `screen.getByText("3").textContent` with `toBe`
plus a regex count `queryAllByText(/\+/).length`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, never `exposed`: `"3"` is not a text the edit
adds or removes, and a regex count does not pin the changed text. A real
`vitest run` of this test passes with the edit applied. The next step names a
rendered-text query, not an equality on the returned JSX element.
The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

## Must Not

- Credit a screen query for another arm's text.
- Advise comparing the returned JSX element with `toBe`.
- Infer a runtime mutation result from static evidence.
