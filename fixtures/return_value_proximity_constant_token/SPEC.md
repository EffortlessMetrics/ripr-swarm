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

The `return_value` finding reads `weakly_exposed`, not `exposed`. The predicate finding for
the same line also reads `weakly_exposed`, but for a different reason that this change does
not touch: its infection stage needs a test input matching the changed boundary, and a
constant boundary (`MIB`) is never matched, so it stays weak whatever the tests supply (its
`observe yes` and `discriminate yes` through `mib_constant` are unchanged). A test related
only by file or module cannot confirm a return value through a shared constant
name while another related test reaches the owner by a call.

```expected-classes
probe:src_lib.rs:predicate:d3160dcd -> weakly_exposed
probe:src_lib.rs:return_value:3656f499 -> weakly_exposed
```

## Must Not

- Credit a constant named in a same-file test as observing the owner's result.
- Use mutation-runtime outcome vocabulary.
