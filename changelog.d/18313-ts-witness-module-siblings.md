<!-- section: Fixed -->
- TypeScript: the node:test retry-loop count witness and the counted
  call-removal witness now read the owner inside a real module. Before, a
  comment, import or unrelated helper beside the owner turned a correct
  `exposed` into `static_unknown` or `weakly_exposed`. A sibling that names the
  owner or sink, runs code at load, re-exports or reaches for `eval` or
  `exports` keeps the conservative verdict (#18313).
