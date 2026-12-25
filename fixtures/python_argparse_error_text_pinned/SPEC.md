# Fixture: python_argparse_error_text_pinned

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The credited twin of `python_argparse_error_text_unread`. The test also reads
the text from `capsys.readouterr().err` and fails after the edit.

## When

The exact diff is analyzed.

## Then

The finding stays `exposed`.

## Must Not

Withhold credit when a test reads standard error.

Refs #20394.
