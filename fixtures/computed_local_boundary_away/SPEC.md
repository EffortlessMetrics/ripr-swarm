# Fixture: computed_local_boundary_away

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #21049

## Given

`label` keeps `value.trim()` in a local and compares its length;
`text.len() <= 3` becomes `text.len() < 3`. The test asserts
`label(" ab ")` to be `"short"`. The trimmed text has length 2, so both
versions return `"short"` and the test passes on both.

## When

`cargo xtask fixtures computed_local_boundary_away` runs the public diff producer.

## Then

Exactly one predicate finding, `infection_unknown`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit an input that never reaches the moved boundary.
