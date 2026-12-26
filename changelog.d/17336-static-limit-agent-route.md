<!-- section: Fixed -->
- When every `no_static_path` finding in a human `ripr check` run is an
  analyzer limitation that tests through the public API cannot close, such as
  a Rust helper path ripr cannot trace from a public entry to the changed
  owner, the closing `Note:` no longer ends with "add co-located tests". It
  says tests through the public API cannot close ripr's tracing limitation and
  to add a test only if an independent check confirms no existing test
  observes the change. When only some findings are analyzer-limited, the Note
  keeps the test route and says to add a test for those only after an
  independently confirmed gap. A limit that a direct test can close keeps the
  test route. That matches each finding's own next step and the agent `stop=`
  lines (#17336).
