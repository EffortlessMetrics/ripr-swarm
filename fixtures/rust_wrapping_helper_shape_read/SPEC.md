# Fixture: rust_wrapping_helper_shape_read

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #20329

## Given

`over` changes from `qty > 10` to `qty >= 10`. The one test passes the owner's
value at the boundary input to a helper whose body is `Ok(over)`, and
compares `.is_ok()` of the wrapped value, which is `true` for either
version.

## When

`cargo xtask fixtures rust_wrapping_helper_shape_read` runs the public diff analyzer.

## Then

The predicate finding reads `weakly_exposed`: the assertion reads only the shape
the helper builds.

## Must Not

- Read `exposed` from an assertion on a variant the helper always builds.
- Claim a runtime mutation outcome; this is static evidence only.
