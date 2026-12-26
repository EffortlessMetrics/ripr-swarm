# Fixture: python_unittest_bool_assert_on_boundary_exposed

Spec: RIPR-SPEC-0108

Additional contract: #17331; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

`is_small(n)` returns `n < 10`; the edit changes it to `n <= 10`. A unittest
`TestCase` asserts `self.assertTrue(is_small(10))`, the changed boundary.
Every class in the test file derives from `unittest.TestCase` alone.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed`: a stock unittest receiver, a provably boolean owner
and the boundary input. #17331 tracks the same test in a file that also has a
mixin-based class, where the assertion reads smoke-only today; this is the
no-mixin control a fix must keep exposed.

The honesty corpus holds this as a `must_stay_exposed` control. Its paired
fixture `python_unittest_mixin_file_off_boundary_weak` is the other half of
the case.

## Must Not

- Downgrade a stock `assertTrue` on the changed boundary.
- Infer a runtime mutation result from static evidence.
