<!-- section: Fixed -->
- TypeScript/JavaScript: the verify command for a related test now follows the
  package that can actually run it. The test's own package takes the route
  when it names tooling of its own: a framework in its manifest or in its own
  config files, or a `scripts.test` that can take the file argument. A
  related test inside the changed file's package keeps that package's route,
  and a related test in a package that names no tooling of its own keeps its
  own facts and names no command, because the changed file's package is not
  its working directory. Before, the changed file's package was always used,
  so the command was missing ("runner unresolved") when only the test's
  package declared the framework, or named a path that did not run from
  either package (#17529).
