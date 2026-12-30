# Architecture

`ripr` is one published package with strong internal module seams.

Repository automation uses unpublished `xtask` and the bounded `repo-policy`
package introduced by #7158 and extended by #7324/#8198. The latter owns
workflow-policy, agent-skill, Git-index executable-file checks and the shared
user-text matcher, with no normal/build dependency on `ripr` or its parser stack.
Both its
lightweight front door and the retained xtask commands share that implementation.
The matcher stays at `xtask/src/policy/user_text.rs` to preserve trusted-base
source pins and workflow capability discovery. `repo-policy` compiles that shared
file directly and includes it in executable identity and build invalidation; the
xtask front door delegates to the package without compiling a second matcher.
This tooling boundary does not split the published product or add a product API.

```text
CLI / LSP / MCP / CI
  -> app
     -> analysis engine
     -> domain
  -> output adapters
```

## Core modules

- `domain`: probe, RIPR evidence, oracle strength, exposure classification.
- `app`: use-case orchestration and public library API.
- `analysis`: diff loading, syntax indexing, probe generation, classification,
  and an additive shared-witness projection over existing findings and seams.
- `output`: human, JSON, and GitHub annotation rendering.
- `cli`: command-line entrypoint.
- `lsp`: experimental `tower-lsp-server` sidecar entrypoint.
- `agent`: bounded repair-loop command production and provenance.
- `config`: `ripr.toml` loading, typed model, language detection.
- `mcp`: bounded read-only Model Context Protocol adapter (`ripr mcp --stdio`;
  [ADR 0022](adr/0022-mcp-is-a-bounded-projection.md)). Shared workspace-status
  projection; no edit or execution authority.
- `provider_contract`: public exact-snapshot DTOs for external proof
  orchestrators; not an analysis or rendering layer.

## Analysis scope

The analysis engine selects Rust files according to mode before building its
syntax-first index:

- `instant`: changed Rust files only.
- `draft` / `fast`: packages touched by the diff.
- `deep` / `ready`: all Rust files in the workspace.

This keeps live feedback narrow while preserving an explicit path to wider
manual or CI scans.

## Design rules

- Static objects are `Probe`s, not mutants.
- Static output never says `killed` or `survived`.
- Unknowns are first-class outcomes.
- Findings must carry evidence and a recommended next step.
- The first release stays syntax-first. Semantic enrichment comes later.
- Behavior changes should preserve a spec-test-code trail so future humans and
  agents can recover intent from repository artifacts.
- Implementation modules should keep a single product responsibility: parsing,
  fact extraction, probe generation, classification, orchestration, or
  rendering.

## Mechanical Guards

Run:

```bash
cargo xtask check-workspace-shape
cargo xtask check-architecture
cargo xtask check-public-api
```

These checks use policy metadata in `policy/workspace_shape.txt`,
`policy/architecture.txt`, and `policy/public_api.txt` to preserve the
one-package public surface and internal module boundaries.
`check-workspace-shape` also reads `policy/unreached-sources.txt` and fails on a
tracked `.rs` file under a package `src/` that no module tree reaches (#17737).
It also fails when more than 250 files in `crates/ripr/tests/` build as their own
test program, because those fill a merge run's disk (#21160). `cargo policy preflight`
applies that limit before a PR is queued. It also refuses a production module whose
file name ends in `_tests`, which the published package would leave out.

See also:

- [Charter](CHARTER.md)
- [Static exposure model](STATIC_EXPOSURE_MODEL.md)
- [Output schema](OUTPUT_SCHEMA.md)
- [Engineering rules](ENGINEERING.md)
- [Spec-test-code traceability](SPEC_TEST_CODE.md)

## Repository convergence control plane

Continuous source-to-swarm convergence is repository automation, not product
analysis behavior and not a new published crate. Its accepted hexagonal
boundary, capability split, source-of-truth direction, and mechanical guards
are defined by
[RIPR-SPEC-0167](specs/RIPR-SPEC-0167-convergence-architecture.md).
