# Fixture: rust_distinct_text_behind_trait

Spec: RIPR-SPEC-0297

## Given

Issue #22858. The changed message is written behind a trait object, so no call path leads from the test to it. The test compares the whole output, and the message stands nowhere else in the workspace.

## When

The exact diff is analyzed.

## Then

The finding is `exposed`: the test fails when the line writes another text.

```expected-classes
probe:src_lib.rs:match_arm:e977fd79 -> exposed
```

## Must Not

- Need a call path to a text that has one source.
- Use mutation-runtime outcome vocabulary.

Refs #22858.
