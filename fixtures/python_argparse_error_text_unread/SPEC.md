# Fixture: python_argparse_error_text_unread

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The text of a `parser.error("...")` call changes. The test of that path asserts
only that the exit status is 2, which `parser.error` gives with any text.

## When

The exact diff is analyzed.

## Then

The finding reads `weakly_exposed` and asks for an assertion on standard
error.

## Must Not

Read an assertion on the exit status as noticing the text.

Refs #20394.
