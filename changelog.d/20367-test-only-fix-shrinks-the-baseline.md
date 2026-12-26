<!-- section: Fixed -->
- A baseline entry can now be removed after a pull request that only adds the
  missing test (#20367). The whole-workspace route, `ripr reports gap-ledger
  --repo-exposure` then `ripr gate evaluate --gap-ledger`, no longer stops with
  "conflicting seam identities" when one function has the same comparison on two
  lines, and a gap that the tests now catch no longer keeps its entry as "still
  present" or stale. `docs/BASELINE_LEDGER_WORKFLOW.md` lists the commands under "After a
  test-only change", and `ripr baseline diff` points there.
