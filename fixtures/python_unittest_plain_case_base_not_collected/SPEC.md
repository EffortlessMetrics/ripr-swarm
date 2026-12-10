# Fixture: python_unittest_plain_case_base_not_collected

Spec: RIPR-SPEC-0028

Governing issue: #17880.

## Given

`tests/support.py` defines a plain class named `TestCase` (assertion helpers,
no base). `tests/test_pricing.py` imports it and defines
`class PriceChecks(TestCase)`. The class is not a `unittest.TestCase` and its
name does not start with `Test`, so neither unittest nor pytest collects it.

## When

`cargo xtask fixtures python_unittest_plain_case_base_not_collected`

## Then

Exactly one finding, `no_static_path`. Native `python -m pytest` and
`python -m unittest discover` both run no test, on the old and the new
`price`.

## Must Not

Read the class as a unittest test class by the base's name alone and promote
the finding to exposed. The RIPR-SPEC-0108 honesty corpus pins this negative.
