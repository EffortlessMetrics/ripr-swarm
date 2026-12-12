# Fixture: rust_field_construction_short_field_name_method_call

Spec: RIPR-SPEC-0001

Owner: analysis-fixtures

Issue: #15274

## Given

`origin_shift` returns `Point { x: dx, y: 1 }`, and the edit changes the
initializer of the one-letter field `y` from `0` to `1`. `Point` also has a
method `y()` that returns the constant `7`. The only test calls that method on
the owner's result: `assert_eq!(origin_shift(3).y(), 7)`. It passes on the old
code and on the new.

## When

`cargo xtask fixtures rust_field_construction_short_field_name_method_call` runs the public diff analyzer.

## Then

Both findings stay `weakly_exposed` with `observation_unconfirmed`. A call of
a method named like the field is not a read of the field.

## Must Not

- Promote either finding to `exposed` because `.y(` follows the owner call.
