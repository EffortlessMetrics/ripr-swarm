# Fixture: settled_chain_return_moved_owner_control

Spec: RIPR-SPEC-0197

## Given

Issue #17328 review negative control. The diff moves `Version::is_stable`
from above `new` to below it and, in the same edit, adds the guard
`self.major >= 1` to its tail:

```rust
// before
self.pre.is_empty()
// after
self.major >= 1 && self.pre.is_empty()
```

Every line of the new owner is an added line and no removed line falls
inside it, but the removed block is the owner's old version. The related
test pins the owner's value at the chain's settled value:

```rust
assert_eq!(Version::new(1).is_stable(), true);
```

## When

```bash
cargo xtask fixtures settled_chain_return_moved_owner_control
```

## Then

On the settled run the added guard is `true`, so the old and new owner
return the same value there (the #8361 added-guard shape): the pin does not
tell the versions apart. A removed line names `is_stable`, so the owner is
not read as new, the settled-chain pin (RIPR-SPEC-0197 short-circuit tails,
item 6) has no established old side, and the `return_value` finding stays
`weakly_exposed`.

```expected-classes
probe:src_lib.rs:call_deletion:1572ced7 -> no_static_path
probe:src_lib.rs:static_unknown:ef596a0c -> static_unknown
probe:src_lib.rs:static_unknown:7a9d90de -> static_unknown
probe:src_lib.rs:predicate:58cd1a88 -> infection_unknown
probe:src_lib.rs:return_value:7b521813 -> weakly_exposed
```

## Must Not

- Promote the `return_value` finding to `exposed` by reading a moved owner
  as one the diff adds new.
- Use mutation-runtime outcome vocabulary.
