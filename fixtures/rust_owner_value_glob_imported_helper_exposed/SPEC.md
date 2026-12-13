# Fixture: rust_owner_value_glob_imported_helper_exposed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0001
Issue: #17276

## Given

`over` changes its returned comparison from `qty > 10` to `qty >= 10`; the
two versions disagree only at `qty == 10`. The test module glob-imports `crate::forwarding::*`, whose `pass` returns its argument, and also holds an unused nested module `decoy` with an ignoring `pass`. The call `pass(over(10))` runs the forwarding helper.

The authored crate compiles. Its one test fails on the old tree and passes on the new tree (`cargo test`
on both), so the test does tell the two apart.

## When

```bash
cargo xtask fixtures rust_owner_value_glob_imported_helper_exposed
```

## Then

The `predicate` finding reads `exposed`: the helper call forwards the
owner's value into the exact assertion.

`rust_owner_value_local_ignoring_helper_weak` is the other half of the pair.

## Must Not

- Lower the finding because the file also declares a helper of the same
  name that ignores its argument, when the call does not run that helper.
- Claim from static evidence that the test catches the change.
