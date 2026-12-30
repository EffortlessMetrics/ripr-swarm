# Fixture: rust_distinct_text_second_source_control

Spec: RIPR-SPEC-0297

## Given

Issue #22858, the control of `rust_distinct_text_behind_trait`. A helper of the tests holds the same message, and the assertion checks that helper. The test passes whatever the changed line writes.

## When

The exact diff is analyzed.

## Then

The finding stays `weakly_exposed`.

```expected-classes
probe:src_lib.rs:match_arm:e977fd79 -> weakly_exposed
```

## Must Not

- Credit a text that another place in the workspace can supply.
- Use mutation-runtime outcome vocabulary.

Refs #22858.
