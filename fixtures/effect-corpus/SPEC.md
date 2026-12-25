# Fixture: effect-corpus

Spec: RIPR-SPEC-0243

## Given

`corpus.json` declares private, exactly pinned Effect v3 and v4 profiles and
semantic source/test pairs. Every runtime row identifies one exact textual edit,
the versions in which it is valid, an expected nonempty test shape, and the
reason that the unchanged test should kill, miss, or time out on that edit.
Seven selected cases additionally declare a static expectation, an exact nonzero
finding count, and a rationale under `analyzer_support: static_contract`.
The manifest reserves the location of a later native static analyzer corpus.
This runtime foundation does not add or enable that analyzer implementation.

## When

`node fixtures/effect-corpus/runtime/replay.mjs` runs the selected real compiler
and test runner against isolated copies of the baseline and each semantic
mutant. `node --test fixtures/effect-corpus/runtime/harness.test.mjs` challenges
the replay instrument with independent compile, baseline, collection, and
expectation failures.
`runtime/static-contract.test.mjs` uses an explicitly supplied real baseline
binary to reject a missing positive classification after the runtime proof passes.

The optional `--ripr /absolute/path/to/ripr` route runs the candidate's normal
TypeScript analysis on a valid diff for each compiling semantic mutant. It does
not install dependencies or build the candidate.

## Then

The baseline must typecheck and pass before a profile's mutations execute.
Every accepted semantic mutant must typecheck. Executed test failures,
successful tests, and timeouts retain distinct outcomes. Import, collection,
compile, process, zero-test, count, and expectation errors fail the corpus.

Reports bind the observations to source, test, manifest, compiler, dependency,
configuration, and runner identities. Optional analyzer observations retain
their native static classifications, count unknowns and missing probes, and
reject `exposed` claims for runtime survivors. The active test count remains
explicit even in the intentional skipped-registration fixture.

Selected static contracts must produce the declared number and classification
of findings. Missing expected exposure fails qualification even when every runtime
outcome is correct. Reports distinguish expected and fulfilled static contracts;
a run without `--ripr` records static qualification as `not_run`.

The cases distinguish construction from execution, eager arguments from deferred
bodies, `map` from `flatMap`, executed assertions from absorbed assertion
defects, selected layers from replacement layers, values from their containers,
and resource completion from observations made before completion. TypeScript's
preview support tier is unchanged by runtime evidence alone.

## Must Not

- Install npm dependencies, execute the corpus, or access the network as part
  of ordinary `ripr check`.
- Count compilation failure, missing tests, collection failure, runner failure,
  or timeout as a behavioral kill.
- Credit a discarded or unexecuted Effect solely because the test contains an
  assertion or imports an Effect API.
- Treat recovery, `Effect.as`, a replaced service, materialized failure, or an
  assertion inside an open scope as proof that a changed value is observed.
- Apply v3 Scope, error, yieldable, or fork APIs to v4 without a declared
  version seam.
- Promote the runtime matrix into a claim that the static analyzer supports
  every case or every Effect API.
- Pass the modeled static core by returning unknown for all its positive cases,
  or mark static qualification complete after a runtime-only run.
- Mutate canonical fixtures while replaying a mutant or reuse a failed
  baseline as evidence of a test discriminator.
