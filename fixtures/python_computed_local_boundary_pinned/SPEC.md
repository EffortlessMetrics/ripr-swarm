# Fixture: python_computed_local_boundary_pinned

Spec: RIPR-SPEC-0238

Owner: analysis-fixtures

Issue: #21049

## Given

`label` keeps `value.strip()` in a local and compares its length;
`len(text) <= 3` becomes `len(text) < 3`. The test asserts
`label(" abc ")` to be `"short"`. The stripped text has length 3, so the
old version returns `"short"`, the new one `"abc"`, and the test fails on the
new version.

## When

`cargo xtask fixtures python_computed_local_boundary_pinned` runs the public diff producer.

## Then

Exactly one predicate finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Ask for an argument that spells the compared length.
