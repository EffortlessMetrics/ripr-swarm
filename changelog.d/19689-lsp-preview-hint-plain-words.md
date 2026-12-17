<!-- section: Fixed -->
- Editor: the hint that the default actionable profile shows for a hidden
  TypeScript or Python preview finding now says what ripr found in plain
  words and names the function, for example "preview typescript: weak static
  evidence for `normalizeRequestMethod`, not an actionable gap". Before this,
  it printed internal ids such as `weakly_exposed` and `ts:source/...`. The
  diagnostic data still carries the class ids (#19689).
