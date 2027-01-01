# Fixture: typescript_changed_field_in_object_line

Spec: RIPR-SPEC-0243

Additional contract: #17566.

## Given

`render(name)` returns a one-line object literal,
`{ tag: 'div', text: \`Hello ${name}\` }`. The change edits only the `text`
field (`Hello` to `Hi`). The only test pins the unchanged sibling field:
`expect(render('bo').tag).toBe('div')`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The exact assertion reads `tag`, which the change left at `'div'`, so it
cannot tell the old object from the new one and the finding is
`weakly_exposed`. The missing check names the field that changed,
`text == \`Hi ${name}\``, and the changed-sink note names its new value. Neither
names the first field on the line (`tag == 'div'`).

The honesty corpus independently rejects promotion to `exposed`. The unit
test `missing_check_names_the_changed_field_of_a_one_line_object` supplies the
controls: with a truthiness check, a `text` edit names `text`, a `tag` edit
names `tag`, and an edit of both fields keeps the first-field reading.

## Must Not

- Name an unchanged field as the value a test should check.
- Credit an exact assertion on an unchanged sibling field for the changed one.
- Infer a runtime mutation result from static evidence.
