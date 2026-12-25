# Fixture: python_format_text_case_read

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The same function, and a test that compares `label('Box', 2)` itself with an exact string (#20313).

## When

The text of the `%` format changes from `items` to `Items`, and the comparison fails.

## Then

One `exposed` finding: the assertion reads the case of the text.

## Must Not

Treat every case edit to a format string as unseen. This control bounds the #20313 demotion.
