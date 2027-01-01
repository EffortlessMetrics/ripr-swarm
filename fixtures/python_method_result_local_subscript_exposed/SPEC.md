# Fixture: python_method_result_local_subscript_exposed

Spec: RIPR-SPEC-0238

Additional contract: #17650; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.patch_cache_headers(response)` sets `Cache-Control` on the response it
returns, public for status codes in `(200, 500)`. The diff removes `500`. The
parametrized test binds `response = View().patch_cache_headers(Response(status))`
and asserts `response["Cache-Control"] == expected`, with a `500` case
expecting the public header (the django-health-check shape). The real
`500` case fails on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed` through the bound-receiver branch: the asserted
local holds the whole result of the method called on a `View()` receiver,
so the subscript reads the method's output as the inline call would.

```expected-classes
probe:app_cache.py:python_preview:faf3b5d9 -> exposed
```

## Must Not

- Ask for an assertion on the method's output that the test already makes.
- Infer a runtime mutation result from static evidence.
