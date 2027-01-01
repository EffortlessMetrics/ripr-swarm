# Fixture: return_value_proximity_constant_token

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #18943

## Given

`Size::is_at_least_mib` is new and returns `self.0 >= MIB`. The only test that
calls it, `is_at_least_mib_smoke`, asserts nothing. `mib_constant` shares the
file, calls no function the crate indexes, and asserts
`units.len() as u64 * MIB == 2_097_152`. The constant `MIB` is the same item the
changed expression uses, but that assertion never observes the owner's result.

Reproduced on the `bytesize` crate, where an assertion-free smoke test read
`exposed` because an unrelated `test_sum` named `MIB`.

## When

`cargo xtask fixtures return_value_proximity_constant_token` runs the public diff analyzer.

## Then

Both findings read `reachable_unrevealed`, not `exposed`. `is_at_least_mib_smoke`
reaches the owner but asserts nothing. `mib_constant` calls only standard-library
names, and an inherent owner cannot be reached through them (#17469), so its
assertion lends no oracle: the finding names `no_call_path` for it. A test related
only by file or module cannot confirm a return value through a shared constant
name while another related test reaches the owner by a call.

```expected-classes
probe:src_lib.rs:predicate:d3160dcd -> reachable_unrevealed
probe:src_lib.rs:return_value:3656f499 -> reachable_unrevealed
```

## Must Not

- Credit a constant named in a same-file test as observing the owner's result.
- Use mutation-runtime outcome vocabulary.
