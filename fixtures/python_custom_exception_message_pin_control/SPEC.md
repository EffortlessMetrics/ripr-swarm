# Fixture: python_custom_exception_message_pin_control

Spec: RIPR-SPEC-0238

## Given

`parse` raises `ParseError("Empty document")` for an empty string and, under a second guard, `ParseError("Expected newline at end of document")`, whose message changes to start with a lower-case `e`. `ParseError` is `class ParseError(ValueError): pass` in the same file. A second test pins `pytest.raises(ParseError, match="Expected newline")` on `parse("a=1")`. It passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_custom_exception_message_pin_control`

## Then

The finding stays `exposed`: one pattern matches the old message and not the new one, so it tells the two apart (rule 2, #17973).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:v1-d3114f0e -> exposed
```

## Must Not

Withhold the credit of a pattern that matches only one of the two messages.
