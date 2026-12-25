# Fixture: typescript_tsc_outdir_committed_emit_control

Spec: RIPR-SPEC-0099

Additional contract: #17559.

## Given

`tsconfig.json` maps `src/` to the `tsc` outDir `lib/`. The test imports
`../lib/index.js`, and `lib/index.js` is a committed file (no `.gitignore`
covers it), so it may be hand-written JavaScript rather than build output.
The change swaps the two zero spellings in `src/index.ts`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `no_static_path` with no related test: a committed file at
the import target keeps its own module (#4800 review), so the test is not
credited to the `src/` source. Only a gitignored, untracked emitted file reads
as absent (#17559; proved by
`crates/ripr/tests/typescript_tsc_outdir_ignored_emit.rs`, which needs a real
repository with an ignored file that a committed fixture cannot hold).
The honesty corpus independently rejects any promotion.

```expected-classes
probe:src_index.ts:typescript_preview:e07ea8b5 -> no_static_path
```

## Must Not

- Relate a test to the `src/` source through a committed file at the import.
- Infer a runtime mutation result from static evidence.
