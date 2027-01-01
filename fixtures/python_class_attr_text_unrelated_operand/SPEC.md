# Fixture: python_class_attr_text_unrelated_operand

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`Length` in `src/fx/core.py` carries the class attribute `message_max`, which
`__call__` formats into the `ValidationError` it raises. One test constructs
`Length` and compares an unrelated return value. The other expects the error
and then compares a local it bound to a string literal with the old message.
That local never holds the text `Length` produced.

## When

The sole diff changes `message_max` from
`"Longer than maximum length {max}."` to
`"Longer than the maximum length {max}."` on line 6 of `src/fx/core.py`.

## Then

Exactly one finding is reported for line 6, owned by
`python:src/fx/core.py::Length`, classified `weakly_exposed`: an assertion
carries the old text, but the value it compares is not tied to
`Length.message_max` or to the error the test catches (#15646).

```expected-classes
probe:src_fx_core.py:python_preview:v1-5f28b522 -> weakly_exposed
```

## Must Not

Promote this finding to `exposed` because a related test compares some value
with the old text, or erase it to read clean.
