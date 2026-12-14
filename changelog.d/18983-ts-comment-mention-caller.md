<!-- section: Fixed -->
- TypeScript/JavaScript preview: a comment or string that names an imported
  helper in its caller (``// see `getParams` ``) no longer drops the caller
  edge, so a helper a test runs through that caller reads `static_unknown`
  with indirect reach instead of `no_static_path`. A real non-call use of the
  name in code still drops the edge (#18983).
