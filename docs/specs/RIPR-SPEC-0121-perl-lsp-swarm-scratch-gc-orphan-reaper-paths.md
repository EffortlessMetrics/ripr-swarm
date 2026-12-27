# RIPR-SPEC-0121: perl-lsp-swarm CI scratch-GC orphan-reaper path mismatch

Status: proposed

The implementation and runner evidence belong to `perl-lsp-swarm`. Its
[workflow at the reviewed revision](https://github.com/EffortlessMetrics/perl-lsp-swarm/blob/4f02550b287830ad59a087cb530b5aa5acf63caf/.github/workflows/ripr.yml)
still creates both nested per-run paths described below and searches only
the scratch root during preflight.

Owner: product / swarm

Created: 2026-06-26

Linked issues:

- Campaign 31 Perl repair-routing lane (#1379): downstream CI disk pressure
  traced to orphaned per-run scratch dirs in the `perl-lsp-swarm` repo's
  self-hosted runner lane.

Linked PRs:

- #3841 established the ownership and liveness requirements for the
  `ripr-swarm` reference implementation.

Support-tier impact:

- None. This is a CI hygiene fix in a sibling repository, not a `ripr` product
  behavior, output-contract, or classification change. See
  `docs/status/SUPPORT_TIERS.md`.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` (done).

## Problem

The `perl-lsp-swarm` `ripr.yml` workflow creates per-run scratch dirs:

```text
CARGO_TARGET_DIR=/mnt/ci-scratch/perl-lsp-swarm/ripr-${run_id}-${attempt}
TMPDIR=/mnt/ci-scratch/tmp/ripr-${run_id}-${attempt}
```

But the orphan reaper searches the **parent** at depth 1:

```bash
find /mnt/ci-scratch -maxdepth 1 -name 'ripr-*' -mmin +120 -exec rm -rf {} +
```

That pattern does **not** match either real directory, because both nest one
level below `/mnt/ci-scratch`:

```text
/mnt/ci-scratch/perl-lsp-swarm/ripr-...
/mnt/ci-scratch/tmp/ripr-...
```

The final cleanup step uses `if: always()`. A terminated runner can still
leave before that step finishes. Its target tree can then occupy scratch
space across later runs because the preflight search misses its parent.

## Behavior

The self-hosted preflight considers the two nested roots described above.
A directory is eligible for reclamation only when the workflow can identify
the owning repository and terminal job and hold its exclusive lease. An
active lease, unknown owner or foreign entry leaves the directory in place,
including under the shared temporary root. Directory modification time alone
cannot establish that a job has finished.

The reference is `.github/actions/ci-scratch-lease/action.yml`, used by
`.github/workflows/scratch-gc.yml` in this repository. The consumer needs its
own producer and reaper to agree on ownership and lease identity. The
preflight records reclaimed paths and free space. Normal per-run cleanup
and the separate shared compiler cache retain their existing roles.

## Required Evidence

This is a spec-only deliverable for a sibling repository. The evidence
required to close it is produced **in `perl-lsp-swarm`**, not here:

- After a killed or cancelled run, a subsequent preflight reclaims its
  owned scratch trees once it can verify terminal job state and acquire
  the lease.
- A control keeps an active run tree with an old directory timestamp and
  a foreign or unowned tree under the shared temporary root intact.
- The preflight step log shows the reaped paths.
- `/mnt/ci-scratch` free space stays above the disk-guard threshold across
  consecutive cancellations.

No `ripr` test, golden, or metric is evidence for this spec.

## Non-Goals

- No change to `ripr-swarm`'s CI (its `scratch-gc.yml` is already correct and
  is the reference pattern cited above).
- No change to the `ripr` product, schema, output contract, or classification.
- Host-level disk guards (#1058) are a separate layer; this spec is the
  GitHub-Actions-level sweep only.
- No sccache policy change (intentional cache pressure).

## Acceptance Examples

- A cancelled job leaves an owned target tree and temporary directory.
  Once the reaper establishes terminal job state and holds their lease, it
  removes those trees and records each path.
- Another job still holds a lease on its target tree while its top-level
  timestamp ages. A preflight leaves that tree and a foreign temporary
  directory intact.

## Test Mapping

None in this repo. This spec documents a CI workflow fix for `perl-lsp-swarm`;
there is no `ripr` production or test code to map. Any test belongs in the
`perl-lsp-swarm` repository (e.g., a workflow-level check or a documented
manual verification that a cancelled run's scratch dir is reaped by the next
preflight).

## Implementation Mapping

The consumer owns its per-run directory setup, final cleanup and self-hosted
preflight in `.github/workflows/ripr.yml`. RIPR's scratch-lease action
documents the reference behavior.

## Metrics

No `ripr` metrics are affected or produced. The operability signal lives in
the `perl-lsp-swarm` CI step log (reaped-path count, `du` summary, `df`
free-space), mirroring the `du -sh` / `df -h` reporting block already present
in `ripr-swarm`'s `scratch-gc.yml`.
