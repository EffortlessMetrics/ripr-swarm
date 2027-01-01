# Fixture: python_error_attribute_left_unread

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`find_row` raises `RowMissing(message, status=404)`, whose class keeps the
status in an attribute and gives only the message to its base. The edit makes
the status 410. The test matches the message and reads nothing else of the error.

## When

`cargo xtask fixtures python_error_attribute_left_unread`

## Then

The one finding is `weakly_exposed` and names the attribute (#21907).

## Must Not

Report `exposed`. The test passes before and after the edit.
