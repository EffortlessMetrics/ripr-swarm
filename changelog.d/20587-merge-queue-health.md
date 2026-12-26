<!-- section: Internal / CI -->
- `cargo xtask merge-queue health` reports merges, additions, removals by
  reason, queue length, rebuilt groups and run times over a recent window. It
  only reads GitHub, tells groups that failed and were then cancelled apart
  from superseded ones, and shows an incomplete section as null with a reason
  (#20587).
