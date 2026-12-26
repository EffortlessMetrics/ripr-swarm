# Fixture: python_property_based_sibling_exact_table

Spec: RIPR-SPEC-0238

Additional contract: #17646 (packaging `canonicalize_name` shape).

## Given

`src/names/__init__.py` defines `canonicalize(name)`, which lowercases the
name and replaces `_` and `.` with `-`. `tests/test_names.py` checks it with
a parametrized exact-value table (`canonicalize(name) == expected` over
`"Foo"`, `"foo.bar"` and `"foo_bar"`). `tests/test_props.py` checks it with a
Hypothesis `@given(name=st.text())` idempotence property. The diff changes
the first replacement so `_` is no longer mapped; the real
`test_canonicalize[foo.bar-foo-bar]` and `test_canonicalize[foo_bar-foo-bar]`
fail on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The property-based sibling earns `property_based_test` for its own row only.
The exact-value table is read with that sibling set aside, and it observes
the changed value, so the finding is `exposed`.

```expected-classes
probe:src_names___init__.py:python_preview:9f9b4241 -> exposed
```

## Must Not

- Read `static_unknown` (`property_based_test`) because an unrelated
  property test sits beside a discriminating exact-value test.
- Credit the property-based test's generated inputs as the discriminator.
- Infer a runtime mutation result from static evidence.
