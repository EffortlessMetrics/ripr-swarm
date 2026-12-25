# Fixture: computed_local_boundary_pinned

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21049

## Given

`label` keeps `value.trim()` in a local and compares its length;
`text.len() <= 3` becomes `text.len() < 3`. The test asserts
`label(" abc ")` to be `"short"`. The trimmed text has length 3, so the
old version returns `"short"`, the new one `"ABC"`, and the test fails on the
new version.

## When

`cargo xtask fixtures computed_local_boundary_pinned` runs the public diff producer.

## Then

Exactly one predicate finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Ask for an argument that spells the compared length.
