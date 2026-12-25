# Fixture: struct_field_agreeing_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20934

## Given

`bump` changes the field `minor: minor * 2` to `minor: minor + 2`.
The test asserts `bump(1, 2, 3)`. Both versions build `minor: 4` there, so the
test passes on both.

## When

`cargo xtask fixtures struct_field_agreeing_input` runs the public diff producer.

## Then

Exactly one field-construction finding, `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit a changed field from an exact assertion at an input where both versions
build the same value, or drop the finding.
