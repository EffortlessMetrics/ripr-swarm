# ADR 0030: Go facts come from the installed Go toolchain

Status: proposed

Date: 2026-12-27

Artifact ID: RIPR-ADR-0030

Supersedes: [ADR 0025](0025-go-parser-substrate.md), if accepted

Linked issues:

- [#5533](https://github.com/EffortlessMetrics/ripr-swarm/issues/5533) Go preview contract
- Parent campaign [#5520](https://github.com/EffortlessMetrics/ripr-swarm/issues/5520)

## Context

ADR 0025 chose `tree-sitter-go` so that Go could be analyzed with no Go
toolchain installed. Syntax alone cannot say which method a call selects,
which package a test variant belongs to, or what value a table row holds.
Those are the facts that decide whether a finding is useful. Every open Go
change built on syntax stops at facts, and none emits a finding.

A person who changes Go code has `go` installed. The standard library ships a
parser, a type checker and a package lister that agree with the compiler.

## Decision

`lang-go` embeds the source of one small Go program that uses only the standard
library. For a diff with changed Go files, `ripr`:

1. builds that program with the user's own `go` in a private temporary
   directory;
2. runs it once per changed module;
3. reads one bounded JSON packet, `ripr-go-facts-v1`;
4. projects the packet into the shared finding contract in Rust.

The helper lists packages with `go list`, type-checks them, and walks each test
that can reach a changed place with the concrete values the test uses. It walks
the test again with the old behavior at that one place, and asks whether an
assertion the test makes would then fail.

Bounds:

- No module is downloaded: `GOPROXY=off`, `GOSUMDB=off`, `GOTOOLCHAIN=local`.
- cgo is off and the user's `GOFLAGS` are not used, so custom build tags do not
  apply. Files left out for that reason are named as limits.
- No code from the analyzed repository is executed.
- Interface, function-value, reflection, goroutine and foreign calls that cannot
  be resolved make the result undecided. They never become a gap.
- The program, each test and the whole request have step and time limits. Going
  over one is an undecided result.
- A missing or failing `go` is an error with a reason, never an empty result.

## Alternatives Considered

- **`tree-sitter-go` (ADR 0025).** Works without Go installed. It has no types,
  so RIPR would need its own Go name and method resolution, which is a second
  Go front end.
- **`golang.org/x/tools` (`go/packages`, `go/ssa`).** Gives the same types plus
  a ready intermediate form. It needs a dependency that must be vendored or
  downloaded, and the standard library already covers package listing and type
  checking.
- **Running tests with mutations.** It answers a different question, costs a
  build per change, and executes repository code. It stays the independent way
  to measure these findings.

## Consequences

- The Go toolchain becomes a requirement of Go analysis. A machine without it
  gets an explicit failure for Go files.
- The helper is non-Rust source inside the product crate. It needs a reviewed
  file-policy entry.
- The default build is unchanged: `lang-go` stays off by default.
- Facts are tied to one build context, the host's `GOOS` and `GOARCH` with cgo
  off and no custom tags. A changed file outside it is named as not read.
- If this decision is rejected, only `crates/ripr/src/analysis/language/go/`
  and its feature go away. No shared schema depends on it.
