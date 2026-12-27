# Fixture: python_constructor_raise_with_item_no_credit

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`Config.__init__` changes its negative-retries raise message from
`retries must be non-negative` to `retries must not be negative`. The
unchanged test builds `Config(retries=-1)` inside
`with pytest.raises(ValueError, match="retries must be non-negative"), contextlib.nullcontext(check_retries(-1)):`.
The second item runs `check_retries(-1)` before the body, and that call
raises the expected error, so the test passes with either message.

## When

`cargo xtask fixtures python_constructor_raise_with_item_no_credit`

## Then

The one finding remains `weakly_exposed`. Building the class inside the
exception body is credit for the constructor's changed raise only when
the `with` header lists the exception assertion alone; another item runs
before the body and may raise the expected error itself (#20167).

## Must Not

Report `exposed` or `strong_oracle_observes_constructor_call` credit for
this shape. The governed RIPR-SPEC-0108 honesty corpus independently
forbids that promotion.
