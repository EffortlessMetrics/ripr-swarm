# Julia preview evidence

Evidence for the opt-in Julia adapter (`lang-julia`,
[RIPR-SPEC-0405](../../docs/specs/RIPR-SPEC-0405-julia-preview-package-dispatch-test-numerical-array-native-boundaries.md)).
`ripr` reads source and never runs Julia. The scripts here run Julia offline, to
check that what `ripr` says matches what the tests do.

| File | What it is |
| --- | --- |
| `SmallNumerics/` | A small package with one method per question: dispatch, domain edge, array value, generated code. |
| `cases.toml` | Eleven one-line edits, in `SmallNumerics` and in Combinatorics and NaNMath at pinned commits, with the expected result of each step. |
| `reproduce.jl` | Runs every case in Julia and in `ripr`. |
| `results.toml` | The last recorded run. |
| `calibration.md`, `calibration.tsv` | How the verdicts compare with 991 mutation runs on twelve packages. |

`crates/ripr/tests/julia_preview.rs` runs the `SmallNumerics` cases without
Julia.

## Reproduce

Needs Julia 1.12, git and network access for the two pinned packages.

```bash
cargo build --release -p ripr --features lang-julia
```

```bash
julia fixtures/julia_preview/reproduce.jl target/release/ripr /tmp/ripr-julia
```

It exits nonzero if any step differs from `cases.toml`.
