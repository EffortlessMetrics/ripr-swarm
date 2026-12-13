# Fixture: python_plain_case_base_python_classes_collected

Spec: RIPR-SPEC-0028

Governing issue: #17880.

## Given

`tests/support.py` defines a plain `class TestCase` of assertion helpers and
`tests/test_pricing.py` defines `class PriceChecks(TestCase)`. `pytest.ini`
sets `python_classes = *Checks`, so pytest collects `PriceChecks` by its
name.

## When

`cargo xtask fixtures python_plain_case_base_python_classes_collected`

## Then

An `exposed` finding and no `no_static_path` finding. The native pytest run
passes on the old `price` and fails on the new one.

## Must Not

Drop the tests of `PriceChecks`: a pytest configuration above the test file
that mentions `python_classes` keeps every class below it. This is a control
of `python_unittest_plain_case_base_not_collected`.
