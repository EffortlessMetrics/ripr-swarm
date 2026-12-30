# Fixture: python_constructor_raise_generator_post_init_no_credit

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`Config.__post_init__` changes its negative-retries raise message from
`retries must be non-negative` to `retries must be positive`. The unchanged
test builds the class inside
`pytest.raises(ValueError, match="retries must be non-negative")` as
`Config(retries=-1)`. Here a generator __post_init__ returns a generator unrun, so building the class never runs the
raise, and the test fails on the old and on the new source.

## When

`cargo xtask fixtures python_constructor_raise_generator_post_init_no_credit`

## Then

The one finding stays `weakly_exposed`. Building the class is credited as
running `__post_init__` only for a plain synchronous, non-generator
`__post_init__` under the standard library's `dataclass` (#19746).

## Must Not

Report `exposed` or `strong_oracle_observes_constructor_call` credit for
this shape. The governed RIPR-SPEC-0108 honesty corpus independently
forbids that promotion.
