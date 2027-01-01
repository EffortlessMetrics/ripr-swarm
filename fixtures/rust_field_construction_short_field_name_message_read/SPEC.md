# Fixture: rust_field_construction_short_field_name_message_read

Spec: RIPR-SPEC-0001

Owner: analysis-fixtures

Issue: #15274

## Given

`origin_shift` returns `Point { x: dx, y: 1 }`, and the edit changes the
initializer of the one-letter field `y` from `0` to `1`. The only test
compares the other field and prints the owner's `y` in its failure message:
`assert_eq!(origin_shift(3).x, 3, "y was {}", origin_shift(3).y)`. A message
read never fails the assertion. The test passes on the old code and on the
new.

## When

`cargo xtask fixtures rust_field_construction_short_field_name_message_read` runs the public diff analyzer.

## Then

Both findings stay `weakly_exposed` with `observation_unconfirmed`.

## Must Not

- Promote either finding to `exposed` because a `.y` read appears in the test.
