<!-- section: Fixed -->
- First-hour wording: the repair brief's `Done when` line now says
  "`ripr check` reports no test gap for this change" (a repaired change stays
  listed as noticed by tests, so "no longer shows" never came true); the
  `--worktree` header reads `working tree (HEAD <sha> plus any uncommitted
  changes)` instead of claiming uncommitted changes on a clean tree; the
  unanalyzed-language line on stderr lists the same languages as the
  limitation beside it (Rust, TypeScript/JavaScript, Python); and the brief's
  `Limits:` line no longer prints `.;` between two limits (#17731).
