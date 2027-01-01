# RIPR-SPEC-0243 addendum: an Effect owner's result is read through its runner

**Observation guard, Effect-wrapped owner result (#23845).** In a test file that
imports from the `effect` package, an `exposed` reading is withdrawn to
`weakly_exposed`, with no repair packet, when some strong assertion reaches the
owner's value only through one of these shapes and none reads it directly:

- the value, or the owner itself, is handed to an `effect` function other than
  `Effect.runSync` or `Effect.runPromise`, including `pipe`, the data-last form
  and `Effect.gen`;
- the value passes through a `pipe` or `.pipe` stage that is not one of those
  two runners;
- a member of the run result is read, or destructured, instead of comparing the
  result.

Locals the test body declares are followed. `Effect` is resolved from the
test file's imports: named, aliased and namespace imports of `effect` and
`effect/Effect`, and relative re-exports of `Effect` and `pipe`. An import named `Effect` that
cannot be resolved counts as the package's. A local object, or a relative
module's own object, called `Effect` does not. A test file that imports nothing
from `effect` is not judged by this rule. For effect-family changes an
assertion that never names the owner keeps its side-channel reading.

ripr does not run Effect programs, so value-preserving functions such as
`Effect.provide` are withheld too. A helper declared outside the test body
that wraps the value is not followed and keeps its earlier reading.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/wrapped_effect_result.rs` reads
  the assertion and the imports; `classifier.rs` applies it once, after the
  stages that can credit a related test's assertion.
