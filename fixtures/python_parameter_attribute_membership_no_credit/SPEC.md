# Fixture: python_parameter_attribute_membership_no_credit

Spec: RIPR-SPEC-0238

Additional contract: #17686 (#15632 residual); RIPR-SPEC-0108 (honesty corpus).

## Given

`View.patch_cache_headers(self, response)` computes
`cacheable = response.status_code in (200, 500) and self.max_age`. The diff
removes `500`. The only test builds `Response(200)` and asserts the exact
`Cache-Control` header of the returned response. The real test passes on the
edit, because no test response has status 500.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed` with the missing discriminator
`response.status_code == 500`: the membership subject is an attribute of a
parameter, whose value comes from the object a test builds, which is not read
as an input, so no test input is placed on the removed member.

```expected-classes
probe:app_cache.py:python_preview:faf3b5d9 -> weakly_exposed
```

## Must Not

- Read `exposed` for a membership edit no test input reaches.
- Infer a runtime mutation result from static evidence.
