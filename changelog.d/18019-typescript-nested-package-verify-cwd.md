<!-- section: Fixed -->
- TypeScript: outside Windows, a nested package's verify command now names the
  directory it runs from. The human `verify:` lines, the Safe next action and
  the editor hover print `(cd -- <package dir> && <command>)`, and the preview
  card, repair packet and gap ledger carry `cwd` / `verify_cwd`, as nested
  Python projects do. Root-level packages are unchanged, and on Windows the
  route stays root-relative
  ([#18019](https://github.com/EffortlessMetrics/ripr-swarm/issues/18019)).
