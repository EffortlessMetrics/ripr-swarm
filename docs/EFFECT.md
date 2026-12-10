# Effect programs in the TypeScript preview

RIPR follows a bounded Effect program from the test that executes it to the
assertion that checks its completed payload. Constructing an Effect, running it,
and checking its result are separate facts. This support uses the existing
TypeScript preview adapter and remains advisory.

## Check a change

Enable TypeScript in a project that uses Effect:

```toml
[languages]
enabled = ["rust", "typescript"]
```

Then run the normal diff check:

```sh
ripr check --base main
```

The nearest package metadata must declare a stable Effect version within the
qualified library profiles: **3.22.4 or later in 3.x**, or **4.2.1 or later in
4.x**. These floors apply to all modeled Effect execution, including ordinary
tests that use explicit runners. Earlier releases remain unresolved; RIPR does
not infer historical API availability from the major version alone.

Exact versions and same-major caret or tilde declarations whose lower bound
meets the applicable floor are recognized. Unresolved catalogs, dependency
aliases, prereleases, conflicting majors and unsupported version-specific APIs
receive an explicit limitation.
Enhanced test registration also requires compatible declared package versions:

| Adapter profile | Effect declaration | Vitest declaration |
| --- | --- | --- |
| `@effect/vitest` 0.30.1 or later in 0.30.x | 3.22.4 or later in 3.x | 3.2.0 or later in 3.x, or 4.x |
| `@effect/vitest` 4.2.1 or later in 4.x | 4.2.1 or later in 4.x | 5.x |

Missing or incompatible metadata leaves that execution unresolved. Ordinary
tests using explicit runners do not require the enhanced adapter. A separate
ordinary witness does not depend on another test's Effect profile.

TypeScript paths and Vite/Vitest aliases that replace the Effect package or
test adapter cannot supply library identity. Dynamic or unreadable resolution
configuration is an explicit limitation. Literal aliases for unrelated packages
remain compatible.

Normal analysis does not run the application, load Effect, invoke Vitest, or
require Node. It reads source and bounded package metadata. Changing the package
profile takes effect even when source facts are read from cache.

## What a useful witness looks like

```ts
import { Effect } from "effect"
import { it, expect } from "@effect/vitest"
import { price } from "../src/price"

it.effect("keeps the price", () => Effect.gen(function* () {
  const amount = yield* price()
  expect(amount).toBe(41)
}))
```

For a bounded owner returning a concrete payload, RIPR can connect the owner,
the delegated yield, and the assertion. A replacement receives exact payload
credit only when the modeled before and after values differ and the expected
value distinguishes them. The same value in another test or another program
does not supply that witness.

Before/after payload comparison currently requires an established single-line
replacement. Multi-line edits keep an explicit limitation instead of comparing
the new program with a partially reconstructed old program. If all modeled
invocations produce the same value before and after the edit, the finding points
to the input or behavior change; it does not request an assertion already present.

This superficially similar ordinary Vitest test leaves the program unexecuted:

```ts
import { it } from "vitest"
import { price } from "../src/price"

it("keeps the price", () => price())
```

Use an Effect test, or await `Effect.runPromise(price())` and assert the returned
payload. `Effect.runSync` is also recognized for the supported synchronous
program shapes.

## Execution and observation boundaries

| Shape | Evidence retained |
| --- | --- |
| `Effect.succeed`, `sync`, simple `gen`, supported `fn` owners | Program construction is separate from execution. Concrete payloads can reach exact assertions. |
| Concrete arguments and simple conditions inside a supported program | Literal inputs stay attached to their own execution. A changed comparison needs an input that produces different completed values. |
| Imported, renamed and subpath APIs | The actual import binding supplies identity. A local object named `Effect` does not. |
| `it.effect`, `it.live`, import-rooted `Layer.empty` registration | The returned Effect executes. Other layer setup stays unresolved until its completion is modeled. Ordinary `it` and `test` retain ordinary Vitest behavior. |
| Effect 3 scoped registration | Accepted only under the compatible major profile. |
| Delegated yield, joined runner result | The completed value belongs to a particular execution. |
| `map` returning another Effect, generator returning an Effect | The returned program remains a value until explicitly consumed. |
| `flatMap`, supported identity/projection pipelines | Explicit flattening and retained payload paths can contribute evidence. |
| `as`, constant mapping, error recovery to a constant | The original payload is lost; an assertion on its replacement does not observe it. |
| Error materialization | Error payloads stay separate from success payloads and defects. A wrapper tag alone cannot check a changed payload. |
| Assertion captured by `exit` or a cause handler | Captured assertion defects cannot donate ordinary passing-test discrimination. |
| Failed exact assertion | Later statements receive no execution credit. Both modeled versions failing does not establish a different test outcome. |
| Unjoined promises, unknown providers or unsupported callbacks | Execution or propagation stays unresolved, with a named reason. |
| Property registrations and expected-failure inversion | The actual imported registration is retained as unresolved. Generated arguments and inverted outcomes do not supply ordinary assertion credit. |

The bounded source reader is intentionally narrower than the runtime corpus.
Arbitrary service graphs, timing and retry semantics, resource lifetimes,
concurrent fiber schedules, streams and schema transformations need their own
supported execution and payload paths before receiving static credit. Their
runtime cases check those semantics without claiming that the analyzer models
the whole API.

## Reading the result

The normal finding contains additional evidence:

- `typescript_effect_execution`: `observed`, `not_executed`,
  `executed_unobserved`, or `unresolved`.
- `typescript_effect_profile`: the declared supported major, or `not_required`
  for an independent ordinary witness.
- `typescript_effect_channel`: success, expected error, defect, or unknown.
- `typescript_effect_test` and, when established, `typescript_effect_assertion`:
  the actual source locations used by the witness.
- `typescript_effect`: a specific reason, including missing completion,
  discarded payload, unsupported combinator, or unresolved version.

Known absence of execution or a discriminating payload assertion reads
`weakly_exposed`. Unresolved semantics read `static_unknown`; that is a limit of
the analysis, not an instruction to add a redundant test. Exact observations
use the existing `exposed` static class. None of these classes states whether a
test was executed during the check.

Effect decisions are made before actionability and public rendering. Diff and
repository scans, JSON, terminal output and editor projections consume the same
finding. Effect-specific execution gaps carry concrete guidance; generic
call-removal repair packets are not fabricated for them.

## Retained proof and development commands

The [Effect corpus](../fixtures/effect-corpus/README.md) contains two independent
contracts. The static corpus exercises the real CLI and checks warm-cache
parity. The runtime corpus installs exact private profiles and tests compiling
semantic changes against unchanged test suites.

```sh
cargo test -p ripr --test typescript_effect_registration \
  --test typescript_effect_execution --test typescript_effect_corpus
cargo xtask check-fixture-contracts

npm ci --ignore-scripts --prefix fixtures/effect-corpus/profiles/v3
npm ci --ignore-scripts --prefix fixtures/effect-corpus/profiles/v4
node --test fixtures/effect-corpus/runtime/harness.test.mjs
node fixtures/effect-corpus/runtime/replay.mjs \
  --ripr /absolute/path/to/ripr --report /absolute/path/to/runtime.json
```

The runtime runner rejects a failing baseline, invalid mutation, zero intended
tests, inconsistent pins and instrument failures. Runtime failures, survivors
and timeouts remain separate from static classifications. An `exposed` static
claim paired with a surviving semantic change fails the comparison.
The modeled runtime cases also require their declared static result and finding
count. Missing positive exposure fails qualification even if every runtime test
behaves as expected. A replay without `--ripr` reports static qualification as
`not_run`.
The native validator separately retains the positive and negative core under
both major profiles; changing those cases to runtime-only cannot erase their
acceptance requirements.

The explicit **Effect Corpus Qualification** workflow builds one candidate,
and reuses that executable for both runtime
profiles. It has no ordinary PR trigger. Fast Rust regressions remain in the
existing native test lane; deep runtime qualification is selected when needed.

Contract: [RIPR-SPEC-0027](specs/RIPR-SPEC-0027-typescript-preview-static-facts.md#effect-execution-and-payload-evidence).
API reference: [official Effect testing package](https://github.com/Effect-TS/effect/blob/main/packages/vitest/README.md).
