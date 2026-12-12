# Fixture: rust_new_method_exact_return_assert_exposed

Spec: RIPR-SPEC-0108

Additional contract: #17328 and #17327; #17412 (real-repo honesty pairs,
2026-12-08).

## Given

A new method `Version::is_stable(&self) -> bool { self.major >= 1 }` is added.
The test asserts `assert_eq!(Version::new(1, 0).is_stable(), true)` and
`assert_eq!(Version::new(0, 9).is_stable(), false)`.

## When

Analyze the committed change in `diff.patch`.

## Then

The `return_value` finding is `exposed`: both assertions read the new method's
return directly. #17328 tracks the two-term body `self.major >= 1 &&
self.pre.is_empty()`, where the same test reads `weakly_exposed` today; a fix
must keep this single-term control exposed.

The honesty corpus holds this as a `must_stay_exposed` control. Its paired
fixture `rust_new_method_discarded_return_weak` is the other half of the case.

## Must Not

- Downgrade an exact assertion on the changed method's own return value.
- Infer a runtime mutation result from static evidence.
