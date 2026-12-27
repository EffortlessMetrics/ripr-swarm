# Fixture: python_error_message_repair_skips_uncatchable_class_test

Spec: RIPR-SPEC-0028

## Given

`clip(text, end)` raises `ValueError` for an end below `-1` and `IndexError`
for an end past the text. The diff rewords the `ValueError` message.
`test_clip_keeps_a_prefix` asserts a return value and never raises.
`test_clip_rejects_an_end_past_the_region` sorts first among the exception
tests, but it expects only `IndexError`, which cannot catch a `ValueError`.
`test_clip_rejects_a_negative_end` expects `ValueError` without a `match=`.

## When

`cargo xtask fixtures python_error_message_repair_skips_uncatchable_class_test`

## Then

The finding stays `weakly_exposed`. The repair placement and repair card name
`test_clip_rejects_a_negative_end`, the one related test whose expected class
can catch the changed raise (#19813).

```expected-classes
probe:src_clip.py:python_preview:v1-40ee5036 -> weakly_exposed
```

## Must Not

Suggest adding a `match=` pattern to the `IndexError` test, which can never
observe the changed `ValueError`, or promote the finding.
