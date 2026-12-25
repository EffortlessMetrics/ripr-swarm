# Fixture: rust_wrapping_helper_value_read

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #20329

## Given

`over` changes from `qty > 10` to `qty >= 10`. The one test passes the owner's
value at the boundary input to a helper whose body is `Ok(over)`, and
takes the value out with `.unwrap()`, which only the new
version makes `true`.

## When

`cargo xtask fixtures rust_wrapping_helper_value_read` runs the public diff analyzer.

## Then

The predicate finding reads `exposed`.

## Must Not

- Withhold credit from an assertion on the value the helper wraps.
- Claim a runtime mutation outcome; this is static evidence only.
