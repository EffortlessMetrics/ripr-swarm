# Fixture: rust_non_ascii_owner_name_reach

Spec: RIPR-SPEC-0115

Issue: #18124

## Given

The changed owner is named `prëis`, a non-ASCII Rust identifier. Its only
caller is the public `price`, and the test `big_price` calls `price(20)` and
asserts `60`, which the old `x * 2` would not return.

## When

```bash
cargo xtask fixtures rust_non_ascii_owner_name_reach
```

## Then

The call `prëis(x)` inside `price` is read as a call to `prëis`, so
`big_price` is a related test and the finding is credited exactly as it is
for an ASCII-named owner. Before #18124 the call was read as `is(x)` and the
finding was `no_static_path`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:return_value:e13db884 -> exposed
```

## Must Not

- Read `prëis(x)` as a call to `is`.
- Report `no_static_path` for an owner the test reaches through `price`.
- Claim runtime mutation adequacy.
