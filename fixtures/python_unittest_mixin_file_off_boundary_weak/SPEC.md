# Fixture: python_unittest_mixin_file_off_boundary_weak

Spec: RIPR-SPEC-0108

Additional contract: #17331; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

The same edit (`n < 10` to `n <= 10`). The test file also has `class
MixedTests(HelperMixin, unittest.TestCase)`, and the boundary test asserts
`self.assertTrue(is_small(3))`, an input where old and new agree.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed`: the input is off the boundary. A fix for
#17331 that resolves mixin bases must still leave this agreeing input weak.

The honesty corpus holds this as a `must_stay_weakly_exposed` control. Its
paired fixture `python_unittest_bool_assert_on_boundary_exposed` is the other
half of the case.

The finding carries one direct-aligned Python repair card: the strong
`assertTrue(is_small(3))` oracle reaches the owner, and the card names the
missing `n == 10` boundary input (row in
`gap_decision_ledger/tests/python_repair_card_inventory.rs`).

## Must Not

- Promote the finding at an input where old and new agree.
- Infer a runtime mutation result from static evidence.
