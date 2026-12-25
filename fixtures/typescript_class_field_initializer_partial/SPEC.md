# Fixture: typescript_class_field_initializer_partial

Spec: RIPR-SPEC-0243

Additional contract: #20705.

## Given

The changed line is the value of a class field, `readonly limit = ...`. The
test asserts `new History().limit` exactly and fails on the change.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

ripr indexes no owner for a field value, so there is no finding. The run is
incomplete, with a `typescript_owner_extraction_partial` limitation that names
the class field initializer.

## Must Not

- Report a complete run with nothing to check.
