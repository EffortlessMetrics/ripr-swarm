# Fixture: rust_expect_text_edit_pinned_by_should_panic

Spec: RIPR-SPEC-0240

## Given

Issue #21007, the credited twin of `rust_expect_text_edit_unread`. The test
`#[should_panic(expected = "empty stack")]` reads the new text and fails on the
old one.

## When

The exact diff is analyzed.

## Then

The finding stays `exposed`.

```expected-classes
probe:src_lib.rs:return_value:cee194af -> exposed
```

## Must Not

- Withhold credit when a related test tells the two texts apart.
- Use mutation-runtime outcome vocabulary.

Refs #21007.
