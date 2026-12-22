# Fixture: python_nested_callback_caller_reach_names_limitation

Spec: RIPR-SPEC-0201

## Given

`_render(value, pattern)` defines a nested `repl(match)` and passes it to
`re.sub` as a callback without calling it (the gweis/isodate
`_strfduration.repl` shape from #17437). The diff changes the format string
`repl` returns from `"%02d"` to `"%03d"`. The only test calls `render`, a
same-module function that calls `_render`, and asserts the exact rendered
text, so it runs the callback.

## When

`cargo xtask fixtures python_nested_callback_caller_reach_names_limitation`

## Then

The finding stays `no_static_path` with no related tests, and it names
`static_limit_kind = python_transitive_reach_unresolved` through the
enclosing-factory route: the test reaches the enclosing `_render` through its
caller `render`, and `_render` may run `repl` through the callback. The missing
line no longer says no Python test references the owner.

```expected-classes
probe:src_render.py:python_preview:83afb61e -> no_static_path
```

## Must Not

Promote the finding, list the witness as a related test, or tell the user to
add a test that calls `repl` as if nothing could reach it.
