# Fixture: error_variant_wrapper_callee_only_pin

Spec: RIPR-SPEC-0106

Issue: #3700

## Given

A boxed-error wrapper seam (`parse_summary` converts `try_parse_summary`
through `.map_err(..)`). The only related test calls the inner callee and
pins the exact variant against the callee's own result; no test invokes the
wrapper owner.

## When

```bash
cargo xtask fixtures error_variant_wrapper_callee_only_pin
```

or:

```bash
ripr check --root fixtures/error_variant_wrapper_callee_only_pin/input --diff fixtures/error_variant_wrapper_callee_only_pin/diff.patch --mode fast
```

## Then

The `error_path` probe for `try_parse_summary(raw).map_err(Into::into)`
reports `weakly_exposed` (NOT `exposed`): the test calls the seam's
converted callee, so it relates as `seam_callee_call` (#5335), which
outranks the name/file proximity of its owner-shaped name but establishes
no reach to the wrapper. Reach reads `weak` (low confidence; the changed
owner is not invoked), discriminate reads `weak` (observation_unverified),
and the human report renders the callee-only reach as a note (#15336).
The `call_deletion` probe on the same line still reports `no_static_path`:
nothing invokes `parse_summary`, so its discriminate stage reads `no`. The
callee-only pin supplies variant identity but observes nothing about the
wrapper.

## Must Not

- Classify the wrapper seam as `exposed` when no wrapper-invoking test
  confirms the established variant binding (the BUG-1 false promotion).
- Treat a callee-only exact-variant pin as wrapper observation.
