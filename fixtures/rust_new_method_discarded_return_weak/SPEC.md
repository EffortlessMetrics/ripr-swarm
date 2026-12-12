# Fixture: rust_new_method_discarded_return_weak

Spec: RIPR-SPEC-0108

Additional contract: #17327; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

The same new `is_stable` method. The test calls `let _ = v.is_stable();`,
discards the value, and asserts `assert_eq!(v.minor, 2)`, a field the method
never reads.

## When

Analyze the committed change in `diff.patch`.

## Then

The `return_value` finding is `weakly_exposed`: the test reaches the method
but no assertion reads its return. #17327 tracks the variant where the
unrelated assertion names a field the method reads (`v.major`), which reads
`exposed` today.

The honesty corpus holds this as a `must_stay_weakly_exposed` control. Its
paired fixture `rust_new_method_exact_return_assert_exposed` is the other half
of the case.

## Must Not

- Promote the finding because an unrelated exact assertion sits in the same test.
- Infer a runtime mutation result from static evidence.
