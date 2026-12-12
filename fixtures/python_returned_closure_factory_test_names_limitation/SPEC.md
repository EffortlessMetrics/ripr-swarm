# Fixture: python_returned_closure_factory_test_names_limitation

Spec: RIPR-SPEC-0201

## Given

`make_safe(parse_float)` defines a nested `safe(x)` and returns it without
calling it (the hukkin/tomli `make_safe_parse_float` shape from #17437). The
diff narrows `isinstance(v, (dict, list))` to `isinstance(v, (dict,))` inside
`safe`. The only test calls `make_safe(lambda s: [])("0.1")` under
`pytest.raises(ValueError, match=...)`, so it runs the returned closure.

## When

`cargo xtask fixtures python_returned_closure_factory_test_names_limitation`

## Then

The finding stays `no_static_path` with no related tests, and it names
`static_limit_kind = python_transitive_reach_unresolved` through the
enclosing-factory route: the test related to `make_safe` may call what it
returns. The missing line no longer says no Python test references the owner.

```expected-classes
probe:src_floats.py:python_preview:33c46e4b -> no_static_path
```

## Must Not

Promote the finding, list the witness as a related test, or tell the user to
add a test that calls `safe` as if nothing could reach it.
