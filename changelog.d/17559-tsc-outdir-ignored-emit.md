<!-- section: Fixed -->
- TypeScript preview: a test that imports `tsc` build output
  (`../lib/index.js`) now relates to its `src/` source after a build has
  emitted that file, when the repository ignores the emitted file and does
  not track it. It used to read `no_static_path` with the analysis marked
  complete. A committed emitted file still keeps its own module, and the
  rule also applies to a package `main` under `lib/` or `out/` (#17559).
