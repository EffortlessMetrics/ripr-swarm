# Fixture: two_changed_error_fields_one_unread

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22907

## Given

One line of `check` changed two fields of the returned error: `code` and `text`. The test reads `text` alone, so it passes with any `code`.

## When

`cargo xtask fixtures two_changed_error_fields_one_unread` runs the public diff producer.

## Then

The finding for the returned value reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Clear the line. Nothing reads the changed `code`.
