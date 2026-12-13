# Fixture: rust_qualified_foreign_annotation_receiver

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #19560

## Given

The workspace declares its own `Path` with an inherent `starts_with` that
reaches `inner`, where the changed predicate lives (`x > r.v` becomes
`x >= r.v`). The only test annotates its receiver with the standard library
type, `let q: &std::path::Path`, and calls `q.starts_with("abc")`: the call
is `std::path::Path::starts_with`, which never reaches `inner`.

## When

`cargo xtask fixtures rust_qualified_foreign_annotation_receiver` runs the public diff analyzer.

## Then

The test is not related to the changed predicate through that receiver. The
annotation's last segment `Path` names the workspace type only when its
qualifier is `crate`, `self`, `super` or a workspace crate name; `std` is
none of them, so the receiver stays untyped and the finding does not read
`infection_unknown` with the test related.

```expected-classes
probe:src_lib.rs:predicate:b17e0724 -> no_static_path
```

## Must Not

- Type a receiver as the workspace `Path` from the last segment of
  `std::path::Path`.
- Relate or credit the test through the foreign method.
- Use mutation-runtime outcome vocabulary.
