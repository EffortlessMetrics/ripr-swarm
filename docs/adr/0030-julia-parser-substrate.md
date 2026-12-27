# ADR 0030: Julia Parser Substrate

Status: proposed

Date: 2026-12-27

Artifact ID: RIPR-ADR-0030

Linked issues:

- [#5864](https://github.com/EffortlessMetrics/ripr-swarm/issues/5864) (this decision)
- Parent epic [#5593](https://github.com/EffortlessMetrics/ripr-swarm/issues/5593)

## Context

The Julia preview adapter
([RIPR-SPEC-0405](../specs/RIPR-SPEC-0405-julia-preview-package-dispatch-test-numerical-array-native-boundaries.md))
needs exact spans for changed expressions, method definitions in every form
Julia allows, and the arguments of `@test`. It must work without Julia
installed. [ADR 0025](0025-go-parser-substrate.md) chose tree-sitter for Go, and
the Julia plan assumed the same.

## Spike

The oracle was `Base.JuliaSyntax`, the parser inside Julia 1.12.2. The corpus
was seven packages (StatsBase, OffsetArrays, ForwardDiff, Unitful, DataFrames,
Distributions, StaticArrays) plus Julia's own base and standard library: 1,440
files, 18.2 MB, all accepted by the oracle.

| Check | tree-sitter 0.27.3 + tree-sitter-julia 0.23.1 | fatou-parser 1.0.1 |
| --- | --- | --- |
| Files with a parse error | 125 | 1 |
| `function` definitions, of 13,470 | 103 missing, 7 extra | exact |
| `f(x) = ..` definitions, of 18,410 | 105 missing, 150 extra | 0 missing, 2 extra |
| `@test` family calls, of 54,887 | 638 missing, 552 extra | 1 missing, 1 extra |
| Comparison spans, of 54,961 | 646 missing, 547 extra | 26 missing, 30 extra |
| Parse time for the corpus | 3.5 to 3.9 s | 1.8 to 2.4 s |
| Added to a stripped binary | 6.33 MB | 0.35 MB |
| New crates in the lockfile | 7 | 1 |
| C compiler | needed on every target | not needed |
| License, MSRV | MIT, 1.90 | MIT, 1.95 |

The error counts are not the deciding difference. tree-sitter-julia misreads
common test code without reporting an error:

| Source | Read as |
| --- | --- |
| `@test f(x) ≈ 0.7 atol=1e-3` | `@test ((f(x) ≈ 0.7atol) = 1e-3)` |
| `@test isa(x, T)` | `(@test) isa (x, T)` |
| `if i + 1 < n` | condition `i`, then the statement `+1 < n` |
| `a!=b` | an assignment to `a!` |

The first two are exactly the tolerance and type-check assertions the adapter
must grade.

## Decision

Use **`fatou-parser`**, pinned to `=1.0.1`, behind the non-default `lang-julia`
feature.

1. A silent misreading of an assertion becomes a wrong finding. A refused file
   becomes a disclosed limitation.
2. It gives start and end byte offsets on every node and a lossless tree with
   local recovery, the two properties ADR 0025 asked for.
3. It needs no C compiler, so the five release targets need nothing new.

`analysis/language/julia/syntax.rs` is the only file that may name the crate.
It converts the tree into RIPR-owned types at once.

### Required adapter behavior

- The crate recurses without a limit, and nested square brackets cost
  exponential time. `syntax.rs` bounds brackets, open blocks and operator
  chains before parsing, parses on a thread with its own stack, and turns a
  panic into a refusal.
- Both error channels are read: diagnostics without an `ERROR` node, and
  `ERROR` nodes without a diagnostic. Either marks the file damaged, and a
  damaged file cannot support a gap claim.
- A leading byte-order mark is blanked before parsing.

## Consequences

- Only builds with the `lang-julia` feature compile the crate. A default build
  is unchanged.
- An upgrade is a deliberate edit of the exact pin, checked against the tests
  for the misread shapes.

### Risk accepted

`fatou-parser` has one listed author, was first published in August 2026 and
reached 1.0 this month. ADR 0025 rejected `gosyn` partly for being a
single-maintainer crate. The difference here is that the alternative is wrong on
the input that matters. The exact pin, the one-file boundary and the tests for
the misread shapes limit the exposure.

## Alternatives Considered

- **tree-sitter-julia.** Rejected for the silent misreadings above. Version
  0.25.0 exists only as a git tag and gave the same totals.
- **`mesquite_julia`**, a Rust port of the tree-sitter grammar. It repeats the
  misreadings that were tried and adds 4.96 MB.
- **JuliaSyntax through a `julia` process.** Exact, but it needs Julia
  installed, and RIPR-SPEC-0405 forbids that for passive analysis.
- **Compiler facts** (`code_typed`, JET, `Base.specializations`). These load
  package code. Specializations also exist for calls that never ran: inferring a
  call creates one. They stay possible as an optional, separately labeled source
  of dispatch facts. They must never raise an assertion's strength.

## Revisit criteria

- tree-sitter-julia, or an official Rust build of JuliaSyntax, reads the four
  shapes above correctly;
- `fatou-parser` goes unmaintained, or an upgrade changes the tree shape;
- a real package file is refused by the nesting bounds. Of 2,400 files checked,
  8 were, all because of brackets inside strings.
