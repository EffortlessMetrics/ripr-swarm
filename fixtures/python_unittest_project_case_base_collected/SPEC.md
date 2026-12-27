# Fixture: python_unittest_project_case_base_collected

Spec: RIPR-SPEC-0028

Governing issue: #17880.

## Given

`tests/support.py` defines `class TestCase(unittest.TestCase)`, the project's
own unittest base. `tests/test_pricing.py` imports it and defines
`class PriceChecks(TestCase)`, which both runners collect.

## When

`cargo xtask fixtures python_unittest_project_case_base_collected`

## Then

Exactly one finding, `exposed`. The native test passes on the old `price` and
fails on the new one.

## Must Not

Lose the credit: only a base shown to be a plain class withholds
collection. This is the control of
`python_unittest_plain_case_base_not_collected`.
