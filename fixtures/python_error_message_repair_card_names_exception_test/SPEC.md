# Fixture: python_error_message_repair_card_names_exception_test

Spec: RIPR-SPEC-0028

## Given

The input of `python_error_message_repair_targets_exception_test` with one
change: `test_incorrect_load` checks the raised message with
`assertTrue(str(...))`, which passes on any message that is not empty.
`load(fp)` raises `TypeError("File must be opened in binary mode")` when
`fp.read()` returns text, and the diff changes the message to
`"File should be opened …"`. `test_load` passes a binary file and asserts the
return value; it never raises.

## When

`cargo xtask fixtures python_error_message_repair_card_names_exception_test`

## Then

The finding is `weakly_exposed`. The repair placement and repair card name
`test_incorrect_load`, the related test that already expects the error, not
`test_load`, whose exact return-value assertion sorts first.

```expected-classes
probe:src_loader.py:python_preview:v1-50de886c -> weakly_exposed
```

## Must Not

Suggest adding an exception assertion to `test_load`, which never enters the
changed raise, or promote the finding.
