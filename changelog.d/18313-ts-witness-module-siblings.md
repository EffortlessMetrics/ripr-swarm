<!-- section: Fixed -->
- TypeScript: the node:test retry-loop count witness and the counted
  call-removal witness now read the owner inside a real module. Before, a
  comment, import or unrelated helper beside the owner turned a correct
  `exposed` into `static_unknown` or `weakly_exposed`. A sibling that names the
  owner or sink, runs code at load (a call or assignment in an initializer, a
  decorator, a static block, a side-effect-only import, an implicit conversion
  such as a template interpolation of an object, or a read of a name that is
  not yet initialized), re-exports or reaches for `eval` or `exports` keeps
  the conservative verdict (#18313).
