# Fixture: python_error_attribute_compared

Spec: RIPR-SPEC-0238

## Given

`find_row` raises `RowMissing(message, status=404)`, whose class keeps the
status in an attribute and gives only the message to its base. The edit makes
the status 410. The test matches the message and compares the status.

## When

`cargo xtask fixtures python_error_attribute_compared`

## Then

The one finding is `exposed`.

## Must Not

Take the credit away. The test fails after the edit.
