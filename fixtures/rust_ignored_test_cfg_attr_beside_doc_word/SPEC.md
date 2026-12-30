# Fixture: rust_ignored_test_cfg_attr_beside_doc_word

Spec: RIPR-SPEC-0197

## Given

The `"CA"` arm of `zone(country)` changes from `3` to `2`. The only test pins
`assert_eq!(zone("CA"), 2)` and carries `#[cfg_attr(test, ignore)]`, which
applies `#[ignore]` in every test build, so a default `cargo test` never runs
it (#21248). An earlier `#[doc = "ignore"]` on the test only spells the word.

## When

`cargo xtask fixtures rust_ignored_test_cfg_attr_beside_doc_word` runs the
public analyzer.

## Then

Both match-arm findings read `reachable_unrevealed`, as they do under a
literal `#[ignore]`, and the refusal note names the `cfg_attr` attribute.

## Must Not

- Read `exposed` or `weakly_exposed` from an assertion in a test that never runs.
- Read `static_unknown`: the applied `ignore` is evidence of a gap, not a limit
  of ripr's reading.
- Name `#[doc = "ignore"]` as the attribute that keeps the test from running.
