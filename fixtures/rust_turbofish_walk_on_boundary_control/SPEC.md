# Fixture: rust_turbofish_walk_on_boundary_control

Spec: RIPR-SPEC-0265
Related spec: RIPR-SPEC-0108

Owner: analysis-fixtures

Issue: #15555

## Given

The generic `tally` changes `x.into() > 0` to `x.into() >= 0` inside the
`filter` closure of its tail. The test spells the call with a turbofish,
`tally::<i32>(&[0, 3])`, and pins the count to `1`. The element `0` sits on
the boundary, so only the new version counts it.

The authored crate compiles; its test passes before the diff and fails after
it (the count becomes `2`).

## When

`cargo xtask fixtures rust_turbofish_walk_on_boundary_control` runs the public
diff analyzer.

## Then

The `return_value` finding reads `exposed`: the turbofish call's literal
slice is read like a plain call's, and it feeds the closure an element on the
boundary. This is the positive control for
`rust_turbofish_empty_walk_no_promote`. The `predicate` finding reads
`infection_unknown` in both fixtures: ripr does not evaluate `x.into()`.

On the composed history-sync tree the imported boundary reader also applies
the unresolved operand `x.into()` to the `return_value` finding, so it reads
`infection_unknown`, with or without the turbofish. That under-credit is
tracked on #17712; restore `exposed` when it lands.

```expected-classes
probe:src_lib.rs:predicate:91eac3f9 -> infection_unknown
probe:src_lib.rs:return_value:030f897d -> infection_unknown
```

## Must Not

- Refuse the pin only because the call is spelled with a turbofish.
- Use mutation-runtime outcome vocabulary.
