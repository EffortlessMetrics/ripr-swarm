# Architecture Decision Records

ADRs record decisions that should not be rediscovered or re-litigated in every
PR. They should be short, dated, and focused on consequences.

## Index

| ADR | Status | Decision |
| --- | --- | --- |
| [0001](0001-one-published-package.md) | accepted | Keep one published package with internal module seams. |
| [0002](0002-static-exposure-language.md) | accepted | Use conservative static exposure language. |
| [0003](0003-fixtures-before-analyzer-rewrites.md) | accepted | Build fixture lab before parser and flow rewrites. |
| [0004](0004-docs-as-planning-artifacts.md) | accepted | Track PR-by-PR implementation through docs, specs, and metrics. |
| [0005](0005-scoped-evidence-heavy-prs.md) | accepted | Scope PRs by production risk, not line count. |
| [0006](0006-rust-syntax-substrate.md) | accepted | Use `ra_ap_syntax` behind the syntax adapter for Campaign 2. |
| [0007](0007-lsp-server-framework.md) | accepted | Use `tower-lsp-server` for the LSP sidecar. |
| [0008](0008-typescript-parser-substrate.md) | accepted | Use `oxc_parser` for the TypeScript preview adapter. |
| [0009](0009-python-parser-substrate.md) | accepted | Use `rustpython-parser` for the Python preview adapter; amended 2026-10-22 to allow a bounded workspace import-edge index. |
| [0010](0010-fixture-first-evidence-confidence.md) | accepted | Keep Lane 1 evidence confidence fixture-first and class-scoped. |
| [0011](0011-editor-preview-routing-is-projection-only.md) | accepted | Keep editor preview routing projection-only. |
| [0012](0012-editor-gap-projection-is-read-only.md) | accepted | Keep editor gap projection read-only. |
| [0013](0013-editor-setup-diagnostics-are-read-only.md) | accepted | Keep editor setup diagnostics read-only. |
| [0014](0014-editor-first-pr-projection-is-read-only.md) | accepted | Keep editor first-pr packet projection read-only. |
| [0015](0015-start-here-surfaces-use-canonical-gap-records.md) | accepted | Keep start-here surfaces centered on canonical gap records. |
| [0016](0016-editor-adoption-assurance-remains-read-only.md) | accepted | Keep editor adoption assurance read-only. |
| [0017](0017-editor-gap-queue-is-read-only.md) | accepted | Keep editor actionable gap queue projection read-only. |
| [0018](0018-perl-lsp-fact-substrate.md) | accepted | Use `perl-lsp` batch fact export as the Perl intelligence substrate. |
| [0019](0019-language-adapters-reuse-shared-packet-contract.md) | accepted | Language adapters reuse the shared packet contract: one validator, shared renderers, parity test. |
| [0020](0020-repair-artifacts-carry-producer-identity.md) | accepted | Repair artifacts carry producer identity, repository revision, worktree state, and a bounded content commitment. |
| [0021](0021-static-and-executed-assurance-axes.md) | accepted | Keep static movement, executed verification, receipt issuance, and external runtime mutation on separate axes. |
| [0022](0022-mcp-is-a-bounded-projection.md) | accepted | Keep MCP as a bounded projection over shared RIPR authority. |
| [0023](0023-consumer-evidence-state.md) | accepted | Keep consumer gap state typed and separate from producer analysis outcome. |
| [0024](0024-windows-probe-job-helper.md) | proposed | Replace the Windows PowerShell probe wrapper with a small native Job-object helper built on safe `process-wrap` (no `unsafe` exception). |
| [0025](0025-go-parser-substrate.md) | proposed | Use `tree-sitter` with `tree-sitter-go` as the Go syntax substrate (exact spans, local error recovery). |
| [0026](0026-guarded-test-only-edit-boundary.md) | proposed | Propose one guarded, opt-in, test-only assertion replacement edit class with versioned preconditions (#1902); no edit emission in this slice; acceptance remains a pending design decision on #1902. |
| [0027](0027-one-user-facing-package-lockstep-support-crates.md) | accepted | One user-facing package (`ripr`); internal support crates published in lockstep when compiler-unit evidence requires a split. Supersedes ADR 0001's packaging clause. |
| [0028](0028-no-terminal-styling.md) | superseded | `ripr` emits no terminal styling on any route; `NO_COLOR`, `CLICOLOR`, `CLICOLOR_FORCE` and `FORCE_COLOR` are intentionally inert (#7441). Superseded by ADR 0029. |
| [0029](0029-restrained-terminal-styling.md) | accepted | Restrained terminal styling for `ripr check` human output under an explicit `RIPR_COLOR` auto/always/never policy; `NO_COLOR` always wins; machine formats never styled. Supersedes ADR 0028. |
| [0030](0030-go-toolchain-typed-facts.md) | proposed | Go facts come from a small embedded helper built with the installed Go toolchain (`go list`, `go/types`), not from a syntax-only parser. Would supersede ADR 0025. |
