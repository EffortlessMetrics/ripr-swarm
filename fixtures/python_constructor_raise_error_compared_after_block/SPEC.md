# Fixture: python_constructor_raise_error_compared_after_block

Spec: RIPR-SPEC-0028

## Given

`Config.__init__` changes its negative-retries raise message from
`retries must be non-negative` to `retries must not be negative`. The
unchanged test builds the class inside `pytest.raises(ValueError) as err`
and, after the `with` block, asserts
`str(err.value) == "retries must be non-negative"`.

## When

`cargo xtask fixtures python_constructor_raise_error_compared_after_block`

## Then

The one finding is `exposed` with
`strong_oracle_observes_constructor_call`. The comparison after the
`with` block pins the old message and is not part of the exception body,
so the body is the one class build (#19746 item 5).

## Must Not

Read the comparison after the block as a statement of the exception body,
or withhold the constructor raise credit because of it.
