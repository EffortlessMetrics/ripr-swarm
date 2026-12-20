# Fixture: python_error_message_repair_targets_exception_test

Spec: RIPR-SPEC-0028

## Given

`load(fp)` raises `TypeError("File must be opened in binary mode")` when
`fp.read()` returns text (the hukkin/tomli `load` shape from #17436). The diff
changes the message to `"File should be opened …"`. `test_load` passes a binary
file and asserts the return value; it never raises. `test_incorrect_load`
passes a text file under `assertRaises(TypeError)` and checks the message with
`assertIn(str(...), (msg1, msg2))`, which #17436 part (a) reads as a message
pin when only the old message is among literal members.

## When

`cargo xtask fixtures python_error_message_repair_targets_exception_test`

## Then

The finding is `exposed` (literal membership discriminates the message edit).
The repair placement and repair card name
`test_incorrect_load`, the related test that already expects the error, not
`test_load`, whose exact return-value assertion sorts first.

```expected-classes
probe:src_loader.py:python_preview:v1-50de886c -> exposed
```

## Must Not

Suggest adding an exception assertion to `test_load`, which never enters the
changed raise, or promote the finding.
