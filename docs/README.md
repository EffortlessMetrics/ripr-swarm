# ripr documentation

Start with the [Quickstart](QUICKSTART.md). It covers the CLI, VS Code,
GitHub Actions, and coding-agent paths, including what a no-action or limited
result means.

## Choose a task

| Goal | Start here | What it covers |
| --- | --- | --- |
| Inspect one change | [CLI first hour](QUICKSTART.md#cli-first-hour) | Run `ripr check`, choose the diff, and read the bounded next action. |
| Try a small Rust example | [Your first focused Rust test](how-to/first-rust-test.md) | Create a small crate, inspect one boundary gap, run the focused test, and recheck the same production change. |
| Understand a finding | [Static exposure model](STATIC_EXPOSURE_MODEL.md) · [Terminology](TERMINOLOGY.md) · [User text glossary](USER_TEXT_GLOSSARY.md) · [Finding triage](how-to/triage-a-finding.md) | How RIPR connects changed behavior, related tests, observations, and assertions — and where static analysis stops. |
| Find out why ripr reported nothing or stopped | [Troubleshooting](TROUBLESHOOTING.md) | Match the line on your screen to its cause and fix; every quoted line is checked against the binary. |
| Add one focused test | [Targeted test workflow](TARGETED_TEST_WORKFLOW.md) | Turn one supported gap into a focused test and compare before/after evidence. |
| Try RIPR on one pull request | [First successful PR workflow](FIRST_PR_WORKFLOW.md) | Run one bounded adoption loop and retain reviewer-facing evidence. |
| Work in VS Code | [Editor extension](EDITOR_EXTENSION.md) · [First run to first receipt](EDITOR_FIRST_RUN_TO_FIRST_RECEIPT.md) | Install the extension, inspect saved-workspace diagnostics, and complete one repair receipt. |
| Add advisory CI or review a PR | [CI strategy](CI.md) · [PR review guidance](PR_REVIEW_GUIDANCE.md) | Generate advisory GitHub Actions, read summaries and artifacts, and keep gate authority explicit. |
| Wire ripr into your coding agent | [Agent quickstart](AGENT_QUICKSTART.md) | One command writes the find-gap, write-test, verify loop with a done and stop rule for Claude Code, Codex, or Cursor, plus optional MCP registration. |
| Use RIPR in Muse | [Native Muse plugin](../plugins/muse/ripr/README.md) · [Integration contract](interop/muse-code.md) | Install and update the native package, approve its MCP server, and use the two skills with an MCP-capable RIPR build. |
| Hand work to a coding agent | [Agent dispatch playbook](AGENT_DISPATCH_WORKFLOW.md) | Use the installed CLI, inspect compact context, prepare one repair, verify the test separately, and retain a recoverable handoff. |
| Debug agent artifacts or build an integration | [LLM operator guide](LLM_OPERATOR_GUIDE.md) · [Repair attempt identity](REPAIR_ATTEMPT.md) | Manual artifact plumbing, attempt-bound receipts, source identity and recovery; not required reading for every focused test. |
| Configure RIPR or consume its output | [Configuration](CONFIGURATION.md) · [Output schema](OUTPUT_SCHEMA.md) · [Stability policy](SEMVER.md) | Repository policy, CLI and editor settings, JSON contracts, machine-readable states, and compatibility promises. |
| Understand why you would want RIPR | [Why ripr](WHY_RIPR.md) | The problem, a checked example, and how it differs from coverage, mutation testing and formal verification. |
| Switch from cargo-mutants | [Coming from cargo-mutants](FROM_CARGO_MUTANTS.md) | Command, flag, config, CI and output map, and where the gaps are. |
| See which mutations ripr reasons about | [Mutation operators ripr models](MUTATION_OPERATORS.md) | Per-operator, per-language matrix against cargo-mutants, mutmut and Stryker. |
| Decide whether to adopt RIPR | [Proof and limits](PUBLIC_PROOF.md) | Scoreboard numbers with trends, mutation agreement, verdict-corpus rates, and where RIPR falls short. |
| Check language and workflow maturity | [Support tiers](status/SUPPORT_TIERS.md) · [Language adapter preview](LANGUAGE_ADAPTER_PREVIEW.md) | What is usable, preview, advisory, unavailable, or explicitly limited. |
| Connect another client | [MCP workspace status](interop/mcp.md) · [Other LSP editors](interop/other-editors-lsp.md) · [Neovim LSP recipe](interop/neovim-lsp.md) | Read-only MCP status, Helix/Neovim/Zed setup, and a portable standard-LSP client path. |

[Choose the change](QUICKSTART.md#choose-the-change) for
tracked local edits, committed changes, or a saved patch. When you retain JSON
in CI, [capture the CLI status and diagnostics](EXIT_CODES.md#capture-failures-without-losing-the-diagnosis)
alongside the report.

## Product and engineering reference

- [Product lifecycle](PRODUCT_LIFECYCLE.md) — product learning, swarm development, source release, evidence reuse, and workflow improvement.
- [Command hierarchy](COMMAND_HIERARCHY.md) — which public command owns each task.
- [Architecture](ARCHITECTURE.md) — system boundaries and major components.
- [Behavioral specifications](specs/README.md) — normative product contracts.
- [Architecture decisions](adr/README.md) — durable design choices and rationale.
- [Verification](VERIFICATION.md) — evidence, badges, and non-claim boundaries.
- [LSP repair workflow](LSP_AGENT_REPAIR_WORKFLOW.md) — deeper editor/server repair orchestration after the first-use path.
- [Capability matrix](CAPABILITY_MATRIX.md) and [metrics](METRICS.md) — detailed implementation and evidence state.
- [Sibling-tool contracts](interop/sibling-tools.md) — interoperability boundaries and shared learning.

## Limits, recovery, and installation

- [CLI reference](CLI_REFERENCE.md) — every command and option, generated from the binary's help.
- [Exit codes](EXIT_CODES.md) — the three-value CLI exit contract and what each state means.
- [Static limits](STATIC_LIMITS.md) — what syntax-first evidence could not safely infer, stated as part of the evidence.
- [Repair attempt identity and recovery](REPAIR_ATTEMPT.md) — what a repair attempt is and how to recover its before/edit/after phases.
- [Blocking readiness](BLOCKING_READINESS.md) — when an advisory RIPR gate may require acknowledgement or block CI.
- [Install channels](INSTALL_CHANNELS.md) — every way to get `ripr`, observed against public registries, with their trade-offs.
- [Windows](WINDOWS.md) — shells, paths, line endings, long paths and the editor on Windows.
- [Server provisioning](SERVER_PROVISIONING.md) — extension-owned server installs, including pinned and offline paths.

## Contributing and repository operation

- [Semantic evidence inventory](semantic-evidence-inventory.md) lists retained judgments, output contracts, runtime evidence and sources for corpus authors.
- [Contributing](../CONTRIBUTING.md) — development setup and validation.
- [Agent instructions](../AGENTS.md) and [repository agent workflows](AGENT_WORKFLOWS.md) — skill routing, bounded claims, review and delivery for agents developing RIPR itself; distinct from using RIPR in another project.
- [Scoped PR contract](SCOPED_PR_CONTRACT.md) — keep one coherent change and evidence denominator.
- [PR automation](PR_AUTOMATION.md) — repository review and integration mechanics.
- Agent context: [repository map](agent-context/repo-map.md), [review invariants](agent-context/review-invariants.md), [validation](agent-context/validation.md), and the [PR convergence runbook](agent-context/convergence-runbook.md).
- [Source-of-truth doctrine](source-of-truth/README.md) — proposals, specs, ADRs, plans, policy, proof, and closeout.
- [Spec/proposal system](SPEC_PROPOSAL_SYSTEM.md) — how proposals become reviewed specifications and implementation work.
- [Documentation system](DOCUMENTATION.md) — document roles and maintenance rules.
- [Release website maintenance](site/README.md) — static landing page source and local checks.
- [Knowledge library](LIBRARY.md) — curated reusable learnings.
- [PyPI and npm distribution plan](PYPI_NPM_DISTRIBUTION.md) — proposed package architecture, implementation issues and installed-use acceptance; not a release announcement.
- [Claim package registries](how-to/claim-package-registries.md) — maintainer account, namespace, trusted-publisher and first-publication checklist.
- [OSS Scanner preparation](security/oss-scanner/README.md) — maintainer enrollment prerequisites, security scope, offline qualification and report/patch guidance; not enrollment or scan completion.
