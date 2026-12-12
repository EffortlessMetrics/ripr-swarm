# Fixture: python_predicate_parameter_token_passthrough_field_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

`DecodeError.__init__` picks its message on `if pos >= len(doc):` and stores
`self.doc = doc` unconditionally. The diff changes the predicate to
`if pos >= len(doc) and doc:` (the hukkin/tomli `TOMLDecodeError` shape from
#17434). The edit adds no new token, so the control-flow fallback reads the
line's tokens `pos`, `len` and `doc`. The test binds a local `doc = "v=1"`,
asserts `e.doc == doc` and `str(e) == "bad (at column 2)"` with `pos = 1`, which
passes under both predicates.

## When

`cargo xtask fixtures python_predicate_parameter_token_passthrough_field_no_exposed_credit`

## Then

The finding is not `exposed`: `doc` is an owner parameter, so the test local
`doc` and the pass-through field `e.doc` match the token without observing
which branch ran.

```expected-classes
probe:src_err.py:python_preview:0368cf8c -> weakly_exposed
```

## Must Not

Credit `changed_sink_token` from an owner parameter name on a changed
predicate. The RIPR-SPEC-0108 honesty corpus independently forbids promotion.
