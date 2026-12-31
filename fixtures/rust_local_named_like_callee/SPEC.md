# Fixture: rust_local_named_like_callee

Spec: RIPR-SPEC-0094

Issue: #22721

## Given

`Cache::insert(&mut self, key, value)` calls a private helper
`store(&mut self.rows, key, value)`, and the edit stores `value + 1`. The unit
test binds `let mut store = Cache::new()`, inserts one row and asserts
`store.len() == 1`: a count the edit does not move.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and on the tree after it.

## When

Run `cargo xtask fixtures rust_local_named_like_callee`.

## Then

The changed line names `store` only as the head of a call, so `store` there is
the helper function. The test's `store.len()` names a local of the same name,
which is a different entity and confirms nothing about the changed line. The
`call_deletion` finding reads `weakly_exposed`, as it does when the local is
named `shop`.

## Must Not

- Read `exposed` because a test local has the same name as the changed
  callee.
