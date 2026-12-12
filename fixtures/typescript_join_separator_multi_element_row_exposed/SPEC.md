# Fixture: typescript_join_separator_multi_element_row_exposed

Spec: RIPR-SPEC-0108

Additional contract: #17497; #17412 (real-repo honesty pairs, batch 2).

## Given

`joinWords(words, joiner?)` returns `words.join(joiner ?? "-")`; the edit
changes the fallback separator to `"_"`. A `test.each` table includes the row
`[["foo", "bar"], "foo-bar"]` and asserts
`expect(joinWords(input)).toBe(expected)`.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed`: a two-element input with no joiner shows the
separator. #17497 tracks single-element rows and an explicit joiner, which
read `exposed` today though no input shows the fallback separator; a fix must
keep this control exposed.

The honesty corpus holds this as a `must_stay_exposed` control. No
weakly-exposed partner holds on main today; the partner is the open defect in
#17497.

## Must Not

- Refuse credit for a table row that shows the changed separator.
- Infer a runtime mutation result from static evidence.
