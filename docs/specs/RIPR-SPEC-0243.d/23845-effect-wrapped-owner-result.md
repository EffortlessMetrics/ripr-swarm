# RIPR-SPEC-0243 addendum: an Effect owner's result is read through its runner

**Observation guard, Effect-wrapped owner result (#23845).** An `exposed`
reading is withdrawn to `weakly_exposed`, with no repair packet, when some
strong assertion in a test file that imports the `effect` package reaches the
owner's value only through a hiding shape below, and no strong assertion of a
related test reads it. A file without such an import hides nothing, and its
assertions count only when they name the owner or a local or helper holding it.

Only functions of the `Effect` module can hide a value. The other modules of
the package (`Chunk`, `Schema`, `Equal`, ..) keep the reading they had.

The success value is kept by:

- `runSync` and `runPromise`, which return it; `runSyncExit`,
  `runPromiseExit`, `exit`, `either` and `option`, which return it as an
  outcome;
- `provide`, `provideService`, `provideServiceEffect`, `withSpan`,
  `annotateLogs`, `annotateSpans`, `scoped`, `tap`, `tapError`, `tapBoth`,
  `ensuring`, `onExit`, `zipLeft`, `timeout`, `retry` and `orDie`, for their
  first argument or the piped value. The owner in any other argument is hidden.

Hiding shapes:

- the value, or the owner itself, handed to any other `Effect` function
  (`as`, `map`, `flatMap`, `andThen`, `zipRight`, `flip`, `gen`, `all`,
  `isEffect`, ..), also in the data-last form or as a `pipe` stage;
- a `pipe` or `.pipe` stage that is not an `effect` function and not a local
  bound to a keeping call;
- `_tag` read from an outcome, or a predicate (`Exit.isSuccess`,
  `Either.isRight`, `Option.isSome` and their opposites) applied to one. The
  whole outcome, its payload and a field of a plain run result are read as
  before;
- a call of a function or object declared in the test file or body that names
  a hiding function.

The rule does not apply when every value the owner's own source returns is a
literal or operator expression, or the owner is `async`: it returns no Effect.

`Effect` is resolved from the test file: named, aliased and namespace imports
of `effect` and `effect/Effect`, top-level and body aliases of them,
`await import('effect')`, a string-literal member (`Effect['as']`), and
relative re-exports of `Effect` and `pipe`. An import named `Effect` that
cannot be resolved counts as the package's. A local object, or a relative
module's own object, called `Effect` does not. For effect-family changes an
assertion that never names the owner keeps its side-channel reading.

ripr does not run Effect programs. A helper imported from another file is not
followed and keeps the earlier reading.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/wrapped_effect_result.rs` reads
  the assertion, the imports and the owner's returns; `classifier.rs` applies
  it once, after the stages that can credit a related test's assertion.
