# Fixture: python_computed_local_boundary_away

Spec: RIPR-SPEC-0238

Owner: analysis-fixtures

Issue: #21049

## Given

`label` keeps `value.strip()` in a local and compares its length;
`len(text) <= 3` becomes `len(text) < 3`. The test asserts
`label(" ab ")` to be `"short"`. The stripped text has length 2, so both
versions return `"short"` and the test passes on both.

## When

`cargo xtask fixtures python_computed_local_boundary_away` runs the public diff producer.

## Then

Exactly one predicate finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit an input that never reaches the moved boundary.
