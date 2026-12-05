# Fixture: error_variant_wrapper_foreign_pin

Spec: RIPR-SPEC-0106

Issue: #3700

## Given

A boxed-error wrapper seam (`parse_summary` converts `try_parse_summary`
through `.map_err(..)`). The only related test calls the inner callee but
pins an exact variant against a *different* call (`unrelated_check`, whose
error enum shares the terminal variant name `MalformedSource` under a
different qualifier `OtherError`). The test is named after the callee it
exercises (`try_parse_summary_with_foreign_pin`): before the shared
reach-bearing relation rule (#5335) that name anchor supplied owner reach;
it no longer does, and the test relates through its callee call instead.

## When

```bash
cargo xtask fixtures error_variant_wrapper_foreign_pin
```

or:

```bash
ripr check --root fixtures/error_variant_wrapper_foreign_pin/input --diff fixtures/error_variant_wrapper_foreign_pin/diff.patch --mode fast
```

## Then

The `error_path` probe for `try_parse_summary(raw).map_err(Into::into)`
reports `weakly_exposed` (NOT `exposed`). The foreign pin constrains
another call's result, so no wrapper-to-variant binding is established and
no exact-variant credit is given; the test relates only as
`seam_callee_call` (it calls the converted callee; reach `weak`, low
confidence, the changed owner is not invoked), which the human report
renders as a note. Discriminate reads `weak` (observation_unverified). The
`call_deletion` probe on the same line stays `no_static_path`: nothing
invokes the wrapper.

## Must Not

- Classify the wrapper seam as `exposed` when the exact-variant pin targets
  another call (the BUG-2 false promotion).
- Align equal terminal variant names across different error enums.
