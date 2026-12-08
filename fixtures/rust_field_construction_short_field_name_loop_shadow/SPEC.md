# Fixture: rust_field_construction_short_field_name_loop_shadow

Spec: RIPR-SPEC-0001

Owner: analysis-fixtures

Issue: #15274

## Given

`origin_shift` returns `Point { x: dx, y: 1 }`, and the edit changes the
initializer of the one-letter field `y` from `0` to `1`. The test binds the
owner's result to `p` and checks `p.x`, then a `for p in [Point { x: 0, y: 1
}]` loop shadows `p` and reads `p.y` inside it, so the `y` it reads is not the
owner's. The test passes on the old code and on the new.

## When

`cargo xtask fixtures rust_field_construction_short_field_name_loop_shadow` runs the public diff analyzer.

## Then

Both findings stay `weakly_exposed` with `observation_unconfirmed`.

## Must Not

- Promote either finding to `exposed` because a `.y` read appears in the test.
