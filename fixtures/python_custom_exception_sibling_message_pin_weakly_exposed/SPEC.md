# Fixture: python_custom_exception_sibling_message_pin_weakly_exposed

Spec: RIPR-SPEC-0238

## Given

`parse` raises `ParseError("Empty document")` for an empty string and, under a second guard, `ParseError("Expected newline at end of document")`, whose message changes to start with a lower-case `e`. `ParseError` is `class ParseError(ValueError): pass` in the same file. The only test pins `pytest.raises(ParseError, match="Empty document")` on `parse(" ".strip())`, an input the guard reader does not evaluate, so only the message rule can decide the finding. It passes on the old and the new code.

## When

`cargo xtask fixtures python_custom_exception_sibling_message_pin_weakly_exposed`

## Then

The finding is `weakly_exposed`: the literal pattern matches neither the old nor the new message of the changed raise, so it pins the sibling raise, and a plain same-file exception class keeps its message the way the builtin does (rule 2, #17973).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:v1-d3114f0e -> weakly_exposed
```

## Must Not

Credit the changed message as `exposed` through a message pin on a sibling raise because the exception class is user-defined.
