# Workflow contract test family

Run the family with `cargo test --locked -p repo-policy --test workflow_contracts`.
For a focused replay, append `-- hosted_cache_continuity::` (or another module).

This bounded executable replaces five small integration binaries from source
`46b62971d1ea2e06d916c09e35212c10fe4c7835` (#12914). Each original suite keeps
its module, assertions, platform gates, child-only environment setup and private
scratch names. The three Linux-only suites remain Linux-only inside the portable
target. The target does not change the parent process environment or directory.

`fixtures/inventory-map.json` freezes the native Linux baseline's 29 logical
`(binary_id, full_test_name, ignored)` identities and their one-to-one successor
names. `inventory_contract` compares that mapping with this executable's actual
native complete and ignored-only listings. Missing mappings, duplicate mappings,
omitted native cases and changed ignored state have executable negative controls.
Its six conservation tests are explicitly named separately from the old cases.
Intentional future test additions or
renames must update the mapping/control inventory; an absent case cannot silently
become a smaller successful denominator. Non-Linux rows follow the preserved
module platform gates; native non-Linux execution remains separate proof.

## Post-baseline compiler control

The compiler upgrade (#14539) adds the portable, active case
`workflow_contracts::workflow_action_pins::compiler_setups_use_the_build_pin_or_a_named_exception`.
It is registered in `ADDED_WORKFLOW_CASES`, separately from the frozen baseline
mapping. The existing omitted-case and changed-ignore-state controls exercise
this addition as well as a baseline case.

[Native run 46351680562, shard 1](https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/46351680562/job/141627061652)
observed that exact additional case on head
`f38627890aaf71cf7385c3dcfecc21eecbc502d7`, merge
`4006bb6f8e5871c22e5a4181bb07d55128f01d0e`, with Rust 1.100.0. The inventory
comparison reported no missing cases and this one extra non-ignored case.
That failure is the receipt for registering the addition, not a passing rerun.
The compiler-pin control itself passed in the same run's
[shard 2](https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/46351680562/job/141627061509).
The Linux denominator is 34: 29 baseline identities, eight explicitly retired
cache cases, six current cache cases, six conservation controls and this one
compiler control. The frozen baseline source and all 29 mapping rows remain
unchanged; the repaired comparison still requires native execution.

## Post-baseline incremental-compilation controls

#13964 adds two active `hosted_cache_continuity` cases to `CURRENT_CACHE`:
`reusable_gate_disables_incremental_compilation_for_every_route` and
`incremental_setting_must_apply_to_the_reusable_job`. They read the reusable
gate's job environment, so the frozen baseline mapping is unchanged.

This only reduces repeated linking within one integration family. It changes no
required check, selected features, shard-union verification or production crate.
The 7-GB whole-workspace archive rejected by #11594 is not restored.

## Registering a new workflow's compiler setup (#18470)

`workflow_action_pins::compiler_setups_use_the_build_pin_or_a_named_exception`
checks every `dtolnay/rust-toolchain@` step per file against the reviewed pins,
and also asserts one repo-wide totals literal `[69, 1, 2]` (owned-build setups,
one source MSRV setup, two intentional stable controls). That literal is the
registration point: when a workflow adds or removes a correctly pinned
owned-build setup, bump the first number in the same commit as the workflow
change. The totals failure diffs the actual counts against
`REGISTERED_PER_FILE_COUNTS` in the same test and names only the workflow
file(s) whose count changed, rather than only the number; register a new
workflow there in the same commit too.
