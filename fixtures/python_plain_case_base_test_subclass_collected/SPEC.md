# Fixture: python_plain_case_base_test_subclass_collected

Spec: RIPR-SPEC-0028

Governing issue: #17880.

## Given

`tests/support.py` defines a plain `class TestCase` of assertion helpers.
`tests/test_pricing.py` defines `class PriceChecks(TestCase)`, which no
runner collects by itself, and `class TestPrices(PriceChecks)`, which pytest
collects by its name and which inherits `test_price`.

## When

`cargo xtask fixtures python_plain_case_base_test_subclass_collected`

## Then

An `exposed` finding and no `no_static_path` finding. The native pytest run
passes on the old `price` and fails on the new one.

## Must Not

Drop the tests of `PriceChecks`: a class that anything else names may be
run through that name. This is a control of
`python_unittest_plain_case_base_not_collected`.
