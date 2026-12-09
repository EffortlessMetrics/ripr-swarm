# Fixture: python_unittest_patched_class_receivers_weak

Spec: RIPR-SPEC-0238

Governing issue: #17880 (part B).

## Given

`AgeChecks(TestCase)` asserts the changed boundary with `self.assertTrue` and
`self.assertFalse`. After the class statement the file hands the class to
`helpers.soften(AgeChecks)`, which installs lenient `assertTrue` and
`assertFalse` on it.

## When

`cargo xtask fixtures python_unittest_patched_class_receivers_weak`

## Then

Exactly one finding, `weakly_exposed`. The native test passes on the old and
the new `is_adult`.

## Must Not

Read `self.assertTrue` as unittest's stock method and promote the finding to
exposed: a class whose name is handed on as a value may have been patched by
code this file does not show. The RIPR-SPEC-0108 honesty corpus pins this
negative.
