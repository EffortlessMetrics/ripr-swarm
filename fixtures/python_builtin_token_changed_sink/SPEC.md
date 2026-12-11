# Fixture: python_builtin_token_changed_sink

Spec: RIPR-SPEC-0238

## Given

`src/rx.py` defines `Regex.__init__`, which stores
`self._label: str = "flags=" + str(flags) if flags else ""`; only `__repr__`
reads `_label`. The diff changes `+` to `-` in that conditional expression.
The only test builds `Regex(str("foo"))` and asserts the result of
`validate("afoot")`; it never passes `flags` and never reads `repr(...)`, so
pytest passes with the edit.

## When

```bash
ripr check --root fixtures/python_builtin_token_changed_sink/input --diff fixtures/python_builtin_token_changed_sink/diff.patch
```

## Then

The change reads `weakly_exposed`: a related test reaches `__init__` with an
exact-value oracle, but nothing it asserts observes `_label`.

## Must Not

Credit `exposed` through the changed-sink-token path because the assertion
spells the builtin `str` that the changed line also spells (as an annotation
and a call). A Python builtin name is not changed-sink identity (#19068).
