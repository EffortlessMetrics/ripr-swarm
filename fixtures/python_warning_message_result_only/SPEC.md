# Fixture: python_warning_message_result_only

Spec: RIPR-SPEC-0224

## Given

The text of a `warnings.warn` call written over several lines changes. The only
test checks the result, which both versions return.

## When

`cargo xtask fixtures python_warning_message_result_only`

## Then

The finding is `weakly_exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:v1-81bf94c5 -> weakly_exposed
```

## Must Not

Do not read `exposed` from an exact assertion on a result the message is no
part of.
