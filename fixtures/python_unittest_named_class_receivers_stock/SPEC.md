# Fixture: python_unittest_named_class_receivers_stock

Spec: RIPR-SPEC-0238

Governing issue: #17880 (part B).

## Given

`AgeChecks(TestCase)` asserts the changed boundary with `self.assertTrue` and
`self.assertFalse`. The file names the class again only in ways that hand
nothing on: `super(AgeChecks, self)`, a plain attribute read
(`AgeChecks.LIMIT`) and a construction (`AgeChecks("test_boundary")`).

## When

`cargo xtask fixtures python_unittest_named_class_receivers_stock`

## Then

Exactly one finding, `exposed`. The native test passes on the old `is_adult`
and fails on the new one.

## Must Not

Lose the credit. This is the control of
`python_unittest_patched_class_receivers_weak`.
