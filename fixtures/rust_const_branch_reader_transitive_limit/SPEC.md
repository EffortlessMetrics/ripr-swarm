# Fixture: rust_const_branch_reader_transitive_limit

Spec: RIPR-SPEC-0114

Issue: #19011

## Given

A private `count(text, depth)` declares `const MAX_ITEMS: usize = 3;` and
reads it in a branch condition (`if depth + 1 == MAX_ITEMS`). The only test is
an integration test in `tests/req.rs` that calls the public `Req::parse`,
which calls `count`. The test file names the type through an alias
(`type Request = reqs::Req;`), which the spelled associated-function entry of
RIPR-SPEC-0159 (#5334) does not follow, so the path stays unresolved. (A glob
`use reqs::*;` binds the type since #21301.)
The diff changes the constant to `4`.

## When

```bash
ripr check \
  --root fixtures/rust_const_branch_reader_transitive_limit/input \
  --diff fixtures/rust_const_branch_reader_transitive_limit/diff.patch
```

## Then

The changed declaration reads `static_unknown` with no related test, as
before, and now names the transitive path a test may take to its owner:
`static_limit_kind` is `rust_integration_public_api_path_unresolved`, the stop
reasons add `transitive_reach_unresolved`, and the limitation names the test
`rejects_too_many_items`, the entry `parse` and the owner `count`.

Expected classes (checked by `check-fixture-contracts`):

```expected-classes
probe:src_lib.rs:static_unknown:d155b675 -> static_unknown
```

Re-bless this fixture on Linux when the classifier wording or the digest changes:
`cargo xtask goldens bless rust_const_branch_reader_transitive_limit --reason "RIPR-SPEC-0114:
<reviewed change>"`, which records the reason in a new file under this fixture's `expected/bless-log/`.

## Must Not

- Change the class from `static_unknown`, relate the witness test, or add
  reach credit while the type is an alias. With `use reqs::Req;` or a glob the
  associated-function entry relates the test (true reach: it runs `count`);
  that positive shape is pinned in
  `crates/ripr/tests/assoc_fn_entry_chain_reach.rs`, not here.
- Read a bare unknown that names no test while a call chain from a test
  reaches the owner (#19011).
