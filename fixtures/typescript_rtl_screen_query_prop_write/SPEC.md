# Fixture: typescript_rtl_screen_query_prop_write

Spec: RIPR-SPEC-0243

Additional contract: #17571 (CodeRabbit on #18729).

## Given

A React component halves its prop with `n >>= 1` before returning
`{n > 9 ? "9+" : n + "+"}`, and the edit changes `"9+"` to `"10+"`. The
test renders `<Badge n={18} />` and asserts `screen.getByText("9+")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, never `exposed`. Read statically, `n={18}`
selects the changed `"9+"` arm, but at runtime `n` is 9 and `n + "+"`
renders `9+` on both sides of the edit. A real `vitest run` (jsdom) passes
on the old source, the new source and a mutant that empties the literal.
Any use of the prop outside the parameter list and the returned line
counts as a reassignment, so the arm is never decided. The honesty corpus
independently rejects promotion to `exposed`.

## Must Not

- Decide a conditional arm from a prop value the owner writes before the return.
- Infer a runtime mutation result from static evidence.
