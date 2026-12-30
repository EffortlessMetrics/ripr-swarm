# Fixture: struct_field_separating_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20934

## Given

`bump` changes the field `minor: minor * 2` to `minor: minor + 2`.
The test asserts `bump(1, 5, 3)`. The old version builds `minor: 10` there and the
new one `minor: 7`, so the test fails on the old version.

## When

`cargo xtask fixtures struct_field_separating_input` runs the public diff producer.

## Then

Exactly one field-construction finding, `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Withhold the credit of an assertion at an input where the versions differ.
