<!-- section: Internal / CI -->
- Hosted `cargo xtask ci-policy` runs its remaining policy gates before the
  `covered_by` enumeration build, so a merge-queue entry that fails a cheap
  gate such as `check-architecture` is ejected about 11 minutes sooner (#17438).
