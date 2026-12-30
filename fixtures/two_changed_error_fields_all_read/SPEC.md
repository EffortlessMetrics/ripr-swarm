# Fixture: two_changed_error_fields_all_read

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22907

## Given

One line of `check` changed two fields of the returned error: `code` and `text`. The test reads both fields.

## When

`cargo xtask fixtures two_changed_error_fields_all_read` runs the public diff producer.

## Then

The finding for the returned value reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away: each changed field has its own exact check.
