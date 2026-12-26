# Fixture: python_stored_item_not_in_result

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`put` stores `cache["last"] = count` into the dict its caller passes and returns `count`. A test asserts `put({}, 3) == 3`.

## When

The store changes to `count + 1`. Both versions return `3`, and the test keeps no name for the dict, so it passes on both.

## Then

One `weakly_exposed` finding whose missing check asks for an assertion that reads `cache["last"]` after the call (#17962).

## Must Not

Credit the assertion on the result because it names the owner. That reads `exposed` for a change the test does not notice.
