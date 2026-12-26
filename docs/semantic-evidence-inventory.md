# Semantic evidence inventory

Run `cargo xtask verdict-corpus inventory` from the repository root to index retained semantic evidence offline. The command writes `inventory.json` and `inventory.md` under `target/ripr/reports/semantic-evidence-inventory/`. Use `--out <dir>` to choose a different output directory.

Use a dedicated output directory outside the blessed verdict outputs.
A refresh stages both reports before replacement and rolls back ordinary
write errors. Concurrent readers can observe an intermediate state. After an
interruption, inspect `.inventory-stage` for backups before retrying.

The JSON has `schema_version` 1 and maps each artifact ID to a repository path and, for multi-record files, a row locator. Each record names its source, language when known, responsibility, disposition, limitations and evidence authorities. The Markdown gives counts of artifact records by kind. The source index groups explicit citations of a subject and retains each owner. Neither artifact counts nor source counts are a semantic accuracy denominator.

A verdict label, labeling-time observation and retained mutation run each get their own record. A judged-panel first pass and a later terminal judgment both appear in `overlapping_truth_owners` if they claim truth for the same source. A replay packet records what its producer observed. A golden owns expected product output. A capability row points to the governed declaration. Unjudged selections retain `unknown` truth.

The inventory covers ordinary and manifest-only fixture families, evidence-promotion controls, verdict corpora and their accepted false or missed-credit allowances, Rust and Python panels, runtime calibration, Bun and Perl evidence, real-repository manifests and retained bundles. Language-adapter modules with a declared `#[test]` function are candidates for individual review. Discovery skips examples in comments and strings. It does not expand macros, evaluate build conditions or run tests. A source path in historical free text can refer to an external checkout, a prior scratch run or a proposed case. Such a citation alone cannot establish a present repository artifact.

A reused mutant ID links a receipt to its plan only when the subject, file, operator, mutator and both edit snippets agree. A different edit leaves an unlinked historical receipt with its original outcome and the mismatched fields.

Regenerate after the evidence changes. Review source rows and limitations when selecting a case for migration. Existing fixture files, judgments, support declarations and runtime receipts retain their own authority. [Inventory acceptance](https://github.com/EffortlessMetrics/ripr-swarm/issues/6312)

## JavaScript and TypeScript fixtures

The inventory reads changed paths in `diff.patch` to distinguish JavaScript from TypeScript in executable fixtures whose directory indicates the shared adapter or has no known language. A JavaScript test can exercise a TypeScript change, and a directory named `typescript_*` can contain a JavaScript change. The fixture and its golden outputs share the changed language. Changed `.ts`, `.tsx`, `.mts` and `.cts` files read TypeScript; `.js`, `.jsx`, `.mjs` and `.cjs` files read JavaScript. Within those fixtures the result is `unknown` when the patch changes both languages or any other file, or has a deletion, a rename, a section without hunks or a form the reader cannot parse. It stays `unknown` until an owner can establish a more precise identity. Each linked promotion control retains its own declared language.

## External Perl language facts

The upstream `perl-corpus` owns Perl language-shape and parser facts. RIPR's committed fact packets record their producer and distinguish producer output from edited packets. The external corpus reference has no pinned local case in this inventory. The Perl pack tracks the versioned offline binding. [Perl corpus linkage](https://github.com/EffortlessMetrics/ripr-swarm/issues/6325)
