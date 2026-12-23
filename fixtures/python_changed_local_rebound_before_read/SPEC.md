# Fixture: python_changed_local_rebound_before_read

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`respond` stores `code = 20`, rebinds `code = 7` on the next line, and returns `{"stable": code}`. A test asserts `response["stable"] == 7`.

## When

The first store changes to `code = 21`. Nothing reads that value before the rebinding, so both versions return `{"stable": 7}` and the test passes on both.

## Then

One `weakly_exposed` finding. The changed store is rebound before any read, so no assertion on the result is credited as observing it (#18742).

## Must Not

Credit `strong_oracle_observes_owner_call_through_module` because the assertion reads the owner's result. That reads `exposed` for a change no test can notice.
