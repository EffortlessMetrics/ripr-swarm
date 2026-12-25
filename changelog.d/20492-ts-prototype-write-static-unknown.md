<!-- section: Fixed -->
- TypeScript/JavaScript: when a class's own file writes to its prototype in a
  form ripr does not follow (for example `proto[name] = function () {...}`
  in a loop), a change to a method now reads `static_unknown` and lists the
  related test. Before, it read `no_static_path` with "0 related tests",
  even though a test calls the method (#20492).
