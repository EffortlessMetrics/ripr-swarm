# Fixture: rust_field_construction_closure_operand_custom_default

Spec: RIPR-SPEC-0225

Owner: analysis-fixtures

Issue: #16551

## Given

The edit changes the returned `Point.lift` from 0 to 1. Inside the test, `Point` aliases a type whose hand-written
`default()` reads the owner result. An immediately called closure projects its
`lift` for comparison with 1. The comparison fails on the old code.

## When

`cargo xtask fixtures rust_field_construction_closure_operand_custom_default` runs the public diff analyzer.

## Then

Both `field_construction` and `return_value` read `weakly_exposed`, a
known under-credit. The closure's argument is `Point::default()`, and no
#12010 identity route follows a test-local type alias into a hand-written
`default()` that reads the owner result. Main without the #12010 rule read
`exposed` (#17109).

## Must Not

- Resolve the test-local alias to the outer record that derives `Default`.
