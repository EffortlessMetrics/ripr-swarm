# Fixture: python_result_changed_member_exposed

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`headers_for` stores a `Cache-Control` value for a status of 500 or more. The test asserts `headers_for(500)["Cache-Control"] == "no-cache"`, the key the changed line writes. The real test fails before the edit and passes after it.

## When

The stored value changes from `"no-store"` to `"no-cache"`.

## Then

One `exposed` finding. This is the control for `python_result_other_member_weak` (#17865).

## Must Not

Withhold credit from an assertion that reads the changed key.
