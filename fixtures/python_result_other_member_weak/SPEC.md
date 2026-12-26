# Fixture: python_result_other_member_weak

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`headers_for` stores a `Cache-Control` value for a status of 500 or more. The test asserts `headers_for(500)["Content-Type"] == "text/plain"`, a key the changed line does not write. The real test passes before and after the edit.

## When

The stored value changes from `"no-store"` to `"no-cache"`.

## Then

One `weakly_exposed` finding whose missing check asks for an assertion on `["Cache-Control"]` of the result (#17865).

## Must Not

Credit the assertion because it calls the owner and compares exactly.
