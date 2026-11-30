<!-- section: Fixed -->
- Python: rewriting what a method records into a public container
  (`self.seen.append(n + 1)`), or what a function records into a
  module-level container (`LOG.append(n + 1)`), no longer reads `exposed`
  through a test that only pins the owner's own result. It reads
  `weakly_exposed` when nothing outside the file can read the container: no
  other production file imports the module, the related test uses no name
  from another module, no test anywhere names the container or a reader or
  imports a test helper module, no conftest declares a fixture or hook,
  nothing runs the owner or a reader at import time, and the owner calls
  nothing from another module. Any of those keeps the existing
  verdict (#16010).
