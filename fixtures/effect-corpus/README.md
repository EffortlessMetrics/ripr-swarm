# Effect corpus

This runtime foundation checks what real Effect programs and tests execute, then compares
explicit semantic changes with those tests. It keeps runtime outcomes separate
from ripr's static exposure evidence. A passing runtime corpus does not establish
analyzer support for every Effect API.

`corpus.json` contains the source, test, version profiles, single replacement,
expected runtime outcome, and reason for every case. It also declares the bounded
static classifications required for seven qualification targets. This foundation
does not add Effect analysis to `ripr check`. Native analyzer implementation and
its positive CLI acceptance tests are separate work. The runtime cases include
tests that miss the changed behavior; their expected `survived` outcomes are
useful controls.

The manifest's `static_manifest` field reserves the later static corpus location.
The runtime replay does not read that file or require it to exist.

## Pinned profiles

| Profile | Effect | @effect/vitest | Vitest | TypeScript |
| --- | --- | --- | --- | --- |
| `v3` | 3.22.6 | 0.30.1 | 3.2.4 | 5.9.3 |
| `v4` | 4.2.1 | 4.2.1 | 5.1.2 | 5.9.3 |

Both profiles are private packages with npm lockfiles. The runner checks the
manifest, package, lockfile, and installed versions before executing anything.
Use Node 22.12 through 22.x, 24.x, or 26+ as specified by the profile engines. The v4 Vitest
pin does not support Node 20. The lockfiles pin transitive dependencies too.

Dependency installation is an explicit setup step:

```sh
npm ci --ignore-scripts --prefix fixtures/effect-corpus/profiles/v3
npm ci --ignore-scripts --prefix fixtures/effect-corpus/profiles/v4
```

The replay runner never installs packages or contacts a package registry. Normal
`ripr check` does not import the runner, install these packages, or execute Effect
tests. The corpus uses no HTTP servers, external services, or production data.

## Run the runtime contract

From the repository root:

```sh
node fixtures/effect-corpus/runtime/replay.mjs
node --test fixtures/effect-corpus/runtime/harness.test.mjs
```

The first command typechecks and runs the baseline for each profile, typechecks
each explicit mutant, and runs its unchanged test. The second challenges the
instrument with a compile-invalid mutation, a failing baseline, a zero-test suite,
an intentionally wrong expectation, a replacement that cannot be applied, and
an explicit interruption that must remain distinct from a timeout, and dollar
tokens that must retain their literal source bytes during replacement.
They also verify that a runtime-only run leaves static qualification explicitly
`not_run`.

Focused commands:

```sh
node fixtures/effect-corpus/runtime/replay.mjs --profile v3 --baseline-only
node fixtures/effect-corpus/runtime/replay.mjs --profile v4 --typecheck-only
node fixtures/effect-corpus/runtime/replay.mjs --case caught-assertion
node fixtures/effect-corpus/runtime/replay.mjs --list
node fixtures/effect-corpus/runtime/replay.mjs --report /absolute/path/report.json
```

`--case` can be repeated. A selection with no cases fails. `--baseline-only`
does not establish mutant outcomes, and `--typecheck-only` does not establish
runtime behavior. `--list` validates the manifest without requiring installed
dependencies.

Each run copies the selected sources into an isolated temporary project under
`.replay/`, links its selected profile's dependencies, and uses the real `tsc`
and Vitest entrypoints. The original fixtures are never edited during replay.
The two profile adapters translate only explicit version seams: `catchAll` /
`catch`, `catchAllCause` / `catchCause`, `either` / `result`, `fork` / `forkChild`,
TestClock import location, service declaration, and schema decoder construction.
They are copied into the staged project and resolved by both TypeScript and Vite.

The default wall-clock budget is 600 seconds. Individual typechecks and mutant
test processes have a 30-second ceiling; combined baseline tests have a
120-second ceiling. `--budget-ms` can set a bounded value from 1,000 through
3,600,000. The nontermination fixture uses a 100 ms test deadline. Expired
processes are terminated with their owned process group on Unix and their owned
process tree on Windows. Temporary projects are removed after completion;
`--keep-workdirs` retains them for diagnosis. Reports are written atomically to
`reports/runtime.json` by default.

## What the cases establish

| Family | Observable behavior | Deliberately missed behavior |
| --- | --- | --- |
| Execution | `yield*`, `flatMap`, `suspend`, `runSync`, awaited `runPromise` | Constructed Effects, unyielded Effects, returned nested Effects, `map` and `sync` preserving a nested Effect |
| Eagerness | JavaScript argument evaluation; v4 `mapEager` and `fnUntracedEager` | A blanket assumption that every callback is deferred is invalid |
| Registration | Top-level import aliases, `it.effect.each`, `.fails`, deterministic `.effect.prop`, layer callback APIs | Raw Vitest return values and skipped callbacks |
| Errors | Exact failure payload, `Fail` versus `Die`, an Exit returned as the test Effect | Recovered errors and materialized but uninspected `Exit`, `Either`, or `Result` |
| Propagation | Values reaching an assertion | `Effect.as` replacing a value; cause recovery absorbing an assertion defect |
| Services | The selected production layer supplies the asserted value | A replacement service bypasses the changed production layer |
| Time and retry | A TestClock wakeup boundary and a finite retry count | No real-time sleeps or scheduling-speed assumptions are needed |
| Resources | Cleanup observed after an inner scope closes | An assertion made before finalization cannot observe changed cleanup |
| Fibers | `Fiber.join` delivers the child's value | Joining and discarding that value gives no value discriminator |
| Streams | Exact values from a finite collected stream | Cardinality alone misses element-value changes |
| Schema | A numeric decode constraint exercised at its boundary | This is one concrete decoder family, not full Schema interpretation |
| Harness | A compile-valid nonterminating Effect produces `timeout` | A timeout, compile error, or collection failure is never counted as a kill |

The scope registration cases use `it.scoped` in v3 and `it.effect` in v4.
In the pinned v4 adapter both `it.effect` and `it.live` supply Scope; v3 also
has separate `scoped` and `scopedLive` registrations. The ordinary `it` call
still delegates to Vitest.

Exit itself remains executable in both majors. Returning `Effect.runSyncExit(x)`
directly from an Effect test runs that Exit, so a Failure fails the test. Returning
`Effect.succeed(Effect.runSyncExit(x))` instead succeeds with the Exit as a value.
Similarly, `Effect.sync(() => anEffect)` returns a nested value, whereas
`Effect.suspend(() => anEffect)` executes the returned Effect.

Property return values also differ. The pinned v3 adapter delegates to
fast-check, whose predicate must return `true` or no value to pass. The pinned
v4 adapter accepts successful values except `false`. A matcher call can return
an assertion object at runtime even when its type appears to be void. The common
property fixture therefore performs its assertion in a block and explicitly
returns `true`; a passing assertion expression alone is not a portable property
result.

These cases do not qualify arbitrary services, detached fibers, unbounded
streams, custom schedulers, external I/O, mixed parallel causes, generated
wrappers, or the entire Effect ecosystem. Their next useful additions need
explicit source changes and an oracle that can distinguish the intended
behavior.

## Outcome rules and receipts

A mutant receives `killed` only after its profile baseline passes, the mutant
typechecks, and Vitest reports a completed failed test. A completed successful
test produces `survived`. Test and process timeouts produce `timeout`, with their
origin recorded separately. Compilation errors and runner, import, or test-shape
failures retain separate failure states.

A setup observer preserves Vitest's actual abort reason in test metadata. This
matters for Vitest 3, whose JSON reporter can otherwise replace a timeout's
message with `STACK_TRACE_ERROR`. The classifier does not infer a timeout from
the manifest's expected outcome or from elapsed time.

The runner verifies the expected total and active test count for every file.
Skipped callbacks cannot silently turn a fixture into a zero-test pass. The
baseline must pass before any of that profile's mutants run. Expectations never
replace observed results: a mismatch fails the command and remains in the JSON
receipt.

The report contains the manifest and runner hashes, selected source and test
hashes, profile/configuration/lock hashes, resolved package versions, Node and
platform, compile results, runtime counts, bounded failure details, expected and
observed mutant outcomes, and elapsed time. Generated reports and dependencies
are ignored by git. Retain the requested report with the owning verification
receipt when using it to make a claim.

## Compare with a ripr candidate

The optional comparison uses an already-built executable:

```sh
node fixtures/effect-corpus/runtime/replay.mjs --ripr /absolute/path/to/ripr
```

The runner records its version and binary hash, writes a TypeScript configuration
and a contextual unified diff into each staged mutant project, and invokes
`ripr check --quiet --format json`. Static `classification` fields remain separate
from executed `killed` / `survived` / `timeout` outcomes. Exit codes 0 and 1 are
accepted only with a valid findings report; command failures do not fabricate
static findings.

Any static `exposed` finding for a runtime survivor fails comparison. Unknown
classifications and missing probes are counted separately. The modeled core also
requires positive exposure; returning unknown for every case cannot qualify it.

| Cases | Required classification |
| --- | --- |
| `yielded-sync-value`, `runsync-value` | `exposed` |
| `runpromise-awaited`, `aliased-effect-registration` | `exposed` |
| `empty-layer-registration` | `exposed` |
| `deferred-unrun`, `raw-returned-effect` | `not_exposed` |

These seven rows have `analyzer_support: static_contract` and a required
`static_expectation` containing `classification`, `finding_count`, and `rationale`.
Each currently requires exactly one finding. `exposed` and `static_unknown`
expectations require exact classification equality; `not_exposed` forbids
`exposed`. A missing finding fails the declared count even for a negative case.
The other 37 rows retain `analyzer_support: runtime_only`; their semantic outcomes
are not analyzer support promises, and they still cannot earn false exposure.
These declarations are acceptance targets for an Effect analyzer candidate.
An analyzer without that implementation may fail the positive expectations;
runtime-only success does not qualify its static behavior.

The report's `static_qualification` separates expected, evaluated, fulfilled,
failed, instrument-error, and unrun contracts. All seven contracts across both
profiles require 14 fulfilled expectations. Without `--ripr`, this status is
`not_run`, and `success_scope` is `runtime_only` even when all runtime checks pass.
An explicit `--case` selection containing no static contracts reports
`no_contracts_selected` and `success_scope: runtime_only`. A full `--ripr` run
independently requires the retained core, so changing its rows to runtime-only
cannot produce a successful static qualification.

An independent challenge uses a retained real binary that still misses the
`yielded-sync-value` contract:

```sh
RIPR_EFFECT_BASELINE_BIN=/absolute/path/to/baseline-ripr \
RIPR_EFFECT_BASELINE_REPORT=/absolute/path/to/baseline-rejection.json \
node --test fixtures/effect-corpus/runtime/static-contract.test.mjs
```

This test requires a passing runtime baseline, a compiling and killed mutant,
and one real non-exposed analyzer finding. It then verifies that the required
exposure remains unfulfilled and the replay exits with failure. It does not use
a substitute analyzer. The baseline binary is an explicit prerequisite; missing
it fails this separate challenge rather than silently skipping it. The optional
report environment variable retains the rejection receipt.

## Upstream contracts

The pinned installed packages and executions are the authority for this corpus.
The upstream implementation and migration notes explain the version seams:

- [Effect v3 Vitest API](https://github.com/Effect-TS/effect/blob/effect%403.22.6/packages/vitest/src/index.ts)
- [Effect Vitest documentation](https://github.com/Effect-TS/effect/blob/main/packages/vitest/README.md)
- [Effect Vitest runner implementation](https://github.com/Effect-TS/effect/blob/main/packages/vitest/src/internal/internal.ts)
- [Error handling migration](https://github.com/Effect-TS/effect/blob/main/migration/error-handling.md)
- [Yieldable migration](https://github.com/Effect-TS/effect/blob/main/migration/yieldable.md)
- [Forking migration](https://github.com/Effect-TS/effect/blob/main/migration/forking.md)
- [Eager operation tests](https://github.com/Effect-TS/effect/blob/main/packages/effect/test/EffectEager.test.ts)
