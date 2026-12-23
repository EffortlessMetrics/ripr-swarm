<!-- section: Fixed -->
- When the Next step of a TypeScript or JavaScript `no_static_path` finding
  asks for inspection of existing test calls first, and a new test only when
  none observes the change, the `no repair start offered` line below it now
  says the same instead of "add or strengthen the test by hand". Findings
  with another Next step, such as methods and module initializers, keep the
  old line (#18347).
