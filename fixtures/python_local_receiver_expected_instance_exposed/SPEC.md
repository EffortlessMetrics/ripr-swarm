# Fixture: python_local_receiver_expected_instance_exposed

Spec: RIPR-SPEC-0238

Additional contract: #17495; RIPR-SPEC-0108 (honesty corpus).

## Given

`Version.bump_pre(token)` sets `pre = "1"` for an empty token; the edit
changes it to `"0"`. The pytest test binds a local receiver and compares the
result with an instance of the same class:
`v = Version(5); expected = Version(5, "1"); assert v.bump_pre("") == expected`
(the python-semver `tests/test_bump.py` shape). The real test fails on the
edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed` through the bound-receiver branch. The second
construction (`expected = Version(...)`) does not make `v`'s single binding
ambiguous.

```expected-classes
probe:src_ver.py:python_preview:29cea518 -> exposed
```

## Must Not

- Read the receiver as unbound because the expected value constructs the
  same class.
- Infer a runtime mutation result from static evidence.
