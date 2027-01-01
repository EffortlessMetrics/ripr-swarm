# Fixture: rust_field_construction_short_field_name_reassigned_receiver

Spec: RIPR-SPEC-0001

Owner: analysis-fixtures

Issue: #15274

## Given

`origin_shift` returns `Point { x: dx, y: 1 }`, and the edit changes the
initializer of the one-letter field `y` from `0` to `1`. The test binds the
owner's result to `let mut p`, checks `p.x`, then reassigns `p = Point { x: 0,
y: 1 }` before reading `p.y`, so the `y` it reads is not the owner's. A `mut`
receiver can be replaced without a `let` or a field write, so the short-field
read refuses it. The test passes on the old code and on the new.

## When

`cargo xtask fixtures rust_field_construction_short_field_name_reassigned_receiver` runs the public diff analyzer.

## Then

Both findings stay `weakly_exposed` with `observation_unconfirmed`.

## Must Not

- Promote either finding to `exposed` because a `.y` read appears in the test.
