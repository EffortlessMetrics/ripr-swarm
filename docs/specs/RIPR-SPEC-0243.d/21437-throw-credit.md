# RIPR-SPEC-0243 addendum: credit for throw checks

**Throw checks (#21437).** ripr runs the callback of `expect(callback)
.toThrow(..)` on the old and on the changed version (#22921). When the check
passes on the changed version and fails on the old one, the finding reads
`exposed`. Read are `toThrow()`, a built-in error class, a part of the message
as a plain string, a pattern ripr can run, the same with `toThrowError`, and
`.not.toThrow()` without an argument.

- A bare `toThrow()` stays a weak check: it earns credit only when the old
  version does not throw at all.
- An error class that the project defines or replaces settles only
  `toThrow()`, since its constructor may write another message.
- A promise that rejects, a callback ripr cannot run to its end, and a throw
  whose error is not known settle nothing.
- When the edit leaves the guard of `if (..) throw ..` on one line as it was,
  the old version keeps that guard too.

**Where the language throws.** A write to a frozen object, arithmetic that
mixes a BigInt and a number, a callback that is no function, and a private
field read from an object without it end the call with a `TypeError`. A run
that read on there would take a call that throws on both versions for one that
returns.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/version_run/thrown.rs`: what
  the check asks, and whether the thrown error meets it.
- `crates/ripr/src/analysis/language/typescript/classifier/unseen_change.rs`:
  `throw_check` and `owner_versions`.
