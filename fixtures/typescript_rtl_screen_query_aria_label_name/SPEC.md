# Fixture: typescript_rtl_screen_query_aria_label_name

Spec: RIPR-SPEC-0243

Additional contract: #17571 (review of #18212).

## Given

A React component's button changes from `<button>Save</button>` to
`<button aria-label="Save">Submit</button>`. The test renders `<Badge n={10} />`
and asserts `screen.getByRole("button", { name: "Save" })`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, never `exposed`. `"Save"` stops being
rendered text, but `aria-label="Save"` keeps it as the button's accessible
name, so the role query matches on both sides of the edit. A real `vitest run`
(jsdom) passes on the old source, the new source and a mutant that empties
`Submit`. The edit also adds an attribute, so it changes more than rendered
text. The honesty corpus independently rejects promotion to `exposed`.

## Must Not

- Credit a role-name query whose name an attribute on the changed line supplies.
- Infer a runtime mutation result from static evidence.
