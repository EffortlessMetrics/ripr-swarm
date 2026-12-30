# Fixture: rust_moved_threshold_equal_branches

Spec: RIPR-SPEC-0197

Issue: #20308

## Given

`cap(n)` returns 10 from the guard `if n >= 10 { return 10; }` and `n`
otherwise. The edit moves the threshold to `n >= 12`. The unit test asserts
`cap(10) == 10`: 10 takes the guard before the edit and the tail after it,
and both return 10.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and on the tree after it.

## When

Run `cargo xtask fixtures rust_moved_threshold_equal_branches`.

## Then

The moved-threshold reading (#19067) asks for an input where the two
comparisons differ and the branches they pick also return different values.
10 is not such an input (11 is), so the changed comparison reads
`weakly_exposed`.

## Must Not

- Read `exposed` from an input where the guard's return equals the tail.
