# Fixture: rust_turbofish_empty_walk_no_promote

Spec: RIPR-SPEC-0265
Related spec: RIPR-SPEC-0108

Owner: analysis-fixtures

Issue: #15555

## Given

The generic `tally` changes `x.into() > 0` to `x.into() >= 0` inside the
`filter` closure of its tail. The test spells the call with a turbofish,
`tally::<i32>(&[])`, and pins the count to `0`. The slice is empty, so the
closure never runs.

The authored crate compiles and its test passes before and after the diff.

## When

`cargo xtask fixtures rust_turbofish_empty_walk_no_promote` runs the public
diff analyzer.

## Then

Neither finding reads `exposed`. RIPR-SPEC-0265 rule 2 asks the pinned call
to run the closure at least once. It reads the arguments of a turbofish call
exactly as it reads a plain call (#15277), so the empty literal is refused
and the exact pin earns no credit.

```expected-classes
probe:src_lib.rs:predicate:91eac3f9 -> infection_unknown
probe:src_lib.rs:return_value:030f897d -> weakly_exposed
```

## Must Not

- Credit the empty-slice pin because the call is spelled with a turbofish.
- Use mutation-runtime outcome vocabulary.
