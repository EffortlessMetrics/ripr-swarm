<!-- section: Fixed -->
- TypeScript preview: a test of an instance method (`new Box(1).size()`, or an
  object that earlier calls changed) earns `exposed` when its equality holds on
  the changed code alone. A test that the package's `test` script skips, or
  runs with a config ripr did not read, earns nothing this way (#21435, #21436).
