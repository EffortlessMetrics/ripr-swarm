<!-- section: Internal / CI -->
- The legacy `CI` workflow's `Perl and release proof` and `msrv` jobs add the
  8 GB swap file the other `ripr` lib-test builds use, because compiling that
  unit kept losing the hosted runner (#15935).
