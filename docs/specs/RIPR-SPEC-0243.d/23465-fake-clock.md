# RIPR-SPEC-0243 addendum: the fake clock of node:test

**Replaced members (#23465).** `mock.timers.enable(..)`, `tick(..)`,
`runAll(..)`, `setTime(..)` and `reset(..)` replace the clock functions and no
member of a tested class, so they do not withhold the relations of the file's
tests. Neither does `import { mock } from 'node:test'` alone: each use of the name
is read by itself. An import under another name, or a `mock` of another module
(a helper of the project), keeps the limit. A stored `mock` or `mock.timers`, a
computed member of it, and
`mock.method`, `mock.getter`, `mock.setter`, `mock.property` and `mock.module`
keep the limit.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/tests_extract.rs`:
  `drives_the_fake_clock`.
