# ripr: Static Mutation Exposure

**Find potential test gaps while you work.**

ripr highlights changed behavior that appears weakly checked by nearby tests.
Hover a finding to read the evidence, open a related test, or copy a focused
brief for a coding agent. You write the test; ripr helps identify what it
should check.

The extension analyzes the saved workspace. Its findings are static and
advisory, not runtime mutation results.

[VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=EffortlessMetrics.ripr) ·
[Open VSX](https://open-vsx.org/extension/EffortlessMetrics/ripr) ·
[User guide](https://github.com/EffortlessMetrics/ripr/blob/main/docs/EDITOR_EXTENSION.md)

## Install and First Run

Install `EffortlessMetrics.ripr` and open a Rust, Python or TypeScript/JavaScript project (Python and
TypeScript/JavaScript are preview). The released
extension uses a compatible `ripr` already on your `PATH` and otherwise
downloads and caches its matching native server, so you do not need to build
that server with `cargo install ripr`. A `PATH` binary older than the
extension's expected server version does not skip that download; if no
download is possible, the extension still uses it and warns once. Workspace analysis and
test execution still need their own tooling on the workspace host.

ripr analyzes Rust out of the box. TypeScript/JavaScript and Python are preview
languages: the editor routes their files to ripr, and the server analyzes them
when the language is auto-detected (see below) or enabled in a `ripr.toml` file
at the workspace root:

```toml
[languages]
enabled = ["rust", "typescript"]
```

After changing `enabled`, run **ripr: Restart Server** (or reload the window).
With no `ripr.toml`, Python auto-enables on Python project markers or
detectable `.py` files under root `src/`, `tests/` or `test/`, and TypeScript
auto-enables on a `tsconfig.json`, `jsconfig.json`, `deno.json` or
`deno.jsonc`, or detectable `.ts`, `.tsx`, `.mts` or `.cts` files under
`src/` or `tests/`; a `package.json` or JavaScript files alone do not enable it.
[Support tiers](https://github.com/EffortlessMetrics/ripr/blob/main/docs/status/SUPPORT_TIERS.md)
lists per-language conditions.

Open Problems and hover a diagnostic labeled `ripr`. Inspect the changed
behavior, the missing case or assertion, and the related test. With default
settings, use the code lens to open a related test; the diagnostic's code
actions copy its context or refresh. To copy a brief, open the test from a code
action or start a repair, set `ripr.diagnosticProfile` to `full`, run
**ripr: Refresh Full Analysis**, and use the actions on the added diagnostic.
Then make the test edit in your editor.

If the status bar reads `ripr: no project found`, the open folder has no project
file ripr recognizes. Open the project root, or click that item to start anyway
(a JavaScript project with only `package.json` needs this).

If the status bar reads `ripr: no project found`, the open folder has no project
file ripr recognizes. Open the project root, or click that item to start anyway
(a JavaScript project with only `package.json` needs this).

If no diagnostics appear, run `ripr: Show Status`. It shows the selected workspace,
server, analysis state, and next action. `ripr: Show Output` provides the logs.
No diagnostics can mean no finding, limited analysis, or a setup problem; read
the status before drawing a conclusion.

Save files before refreshing analysis. The server analyzes on-disk state only;
unsaved buffer content is never analyzed (any future unsaved-buffer semantics
are owned by [issue #1625](https://github.com/EffortlessMetrics/ripr-swarm/issues/1625)).

## Requirements

The server runs on the host containing the workspace and needs the repository
and its analysis tooling there. The extension does not install that tooling.
For offline use, a pinned binary, or a source-built server, set `ripr.server.path`.
See [Server provisioning](https://github.com/EffortlessMetrics/ripr/blob/main/docs/SERVER_PROVISIONING.md).

This checkout documents **0.11 development**. The latest GitHub release is
[0.10.0](https://github.com/EffortlessMetrics/ripr/releases/tag/v0.10.0);
its [extension README](https://github.com/EffortlessMetrics/ripr/blob/v0.10.0/editors/vscode/README.md)
describes that release. A development extension needs a compatible local server
until matching release assets are available. Do not assume an unreleased server
can be downloaded.

### Behind a proxy

The managed server download uses VS Code's proxy support: set `http.proxy`
(or `HTTPS_PROXY` in the environment VS Code starts from), list hosts that
should go direct in `http.noProxy`, and leave `http.proxySupport` on. The
download still verifies the archive checksum. If no proxy route works, set
`ripr.server.path` to a `ripr` binary or install `ripr` on `PATH`.

## What ripr Does

A test can execute the changed code without checking the behavior that changed.
For example, changing `>` to `>=` needs an equality case with an assertion on
the result. Another test far above the threshold would not distinguish it.

ripr reads changed code and related tests for evidence like this. It explains
what it found and where static analysis stopped. It does not run mutants,
generate tests, or prove test adequacy. Use real mutation testing for
execution-backed confirmation.

The [static exposure model](https://github.com/EffortlessMetrics/ripr/blob/main/docs/STATIC_EXPOSURE_MODEL.md)
and [terminology](https://github.com/EffortlessMetrics/ripr/blob/main/docs/TERMINOLOGY.md)
explain the classifications used in detailed reports.

## Repair a gap

In the development extension, `ripr: Start or Continue Repair` prepares a
supported repair for the current selection. It needs `ripr.diagnosticProfile`
set to `full`, a full refresh and committed source changes. After you add the
test and run it yourself, run the same command to record the static movement.
Read the packet's allowed test files,
proposed assertion, verification route, and stop conditions before editing or
delegating work. A diagnostic alone is not authorization or a complete repair
route.

Use the copied continuation commands to finish the attempt. The before/after
receipt records static evidence movement; retain actual test results separately.
`ripr repair` accepts both repository-scoped seam IDs and `probe:` finding IDs
from `ripr check` (refusing stale or ambiguous IDs rather than guessing).

Follow the [editor repair walkthrough](https://github.com/EffortlessMetrics/ripr-swarm/blob/main/docs/EDITOR_FIRST_RUN_TO_FIRST_RECEIPT.md)
and [repair recovery](https://github.com/EffortlessMetrics/ripr-swarm/blob/main/docs/REPAIR_ATTEMPT.md)
for the complete sequence. The [PR handoff guide](https://github.com/EffortlessMetrics/ripr-swarm/blob/main/docs/EDITOR_FIRST_PR_BRIDGE_WORKFLOW.md)
explains how to use an existing receipt in a PR packet.

## Settings

The following describes the development extension. Most workspaces can start
with the defaults.

| Setting | Purpose | Default |
| --- | --- | --- |
| `ripr.enabled` | Enable saved-workspace feedback. | `true` |
| `ripr.server.path` | Use an explicit server executable. | Empty |
| `ripr.server.args` | Arguments passed to the server. | `["lsp", "--stdio"]` |
| `ripr.server.autoDownload` | Download a matching server when needed. | `true` |
| `ripr.server.version` | Pin a server version. | Empty; match the extension |
| `ripr.server.downloadBaseUrl` | Use an internal download mirror. | Built-in release location |
| `ripr.check.mode` | Choose editor analysis mode. | `inherit`: `ripr.toml`, else `draft` |
| `ripr.baseRef` | Select the Git comparison base. Empty resolves the repository default branch; set it when that fails. | `""` |
| `ripr.includeUnchangedTests` | Include unchanged tests as evidence. | `inherit`: `ripr.toml`, else on |
| `ripr.seamDiagnostics` | Include repository-scoped diagnostics. Needs `ripr.diagnosticProfile` set to `full`. | `inherit`: `ripr.toml`, else on |
| `ripr.diagnosticProfile` | Show actionable routes or full audit output. | `inherit`: `ripr.toml`, else `actionable` |
| `ripr.gitTimeoutMs` | Bound each Git invocation. | `30000` |
| `ripr.refreshDeadlineMs` | Bound one refresh attempt. | `600000` |
| `ripr.trace.server` | Configure language-server tracing. | See extension settings |

## Commands

Start with `ripr: Show Status`, `ripr: Show Output`, and
`ripr: Refresh Full Analysis`. Finding-specific code actions appear on diagnostics.
The development extension also contributes the following commands. Most are
hidden from the Command Palette: it lists Restart Server, Refresh Full
Analysis, Select Workspace Root, Show Output, Show Status, Diagnose Setup, Start
or Continue Repair, Copy Repair Packet at Cursor, Open Settings and Show Main
Analysis Limit. Commands that act on one diagnostic (agent commands, test
brief, suggested assertion, open related test) run from its code actions; assign
a key in Keyboard Shortcuts to run one of the other hidden commands.

<details>
<summary>Command reference</summary>

- `ripr: Restart Server`
- `ripr: Select Workspace Root`
- `ripr: Diagnose Setup`
- `ripr: Start Current Repair`
- `ripr: Start or Continue Repair`
- `ripr: Copy Current Repair Packet`
- `ripr: Copy Repo Gap Map`
- `ripr: First PR - Open Packet`
- `ripr: First PR - Copy Summary`
- `ripr: First PR - Copy Repair Packet`
- `ripr: Copy Repair Packet at Cursor`
- `ripr: First PR - Copy Verify Command`
- `ripr: First PR - Copy Result Record Command`
- `ripr: First PR - Copy Steps to Regenerate Packet`
- `ripr: Inspect Test Gap - Copy Context`
- `ripr: Write Targeted Test - Copy Suggested Assertion`
- `ripr: Write Targeted Test - Copy Brief`
- `ripr: Start Repair - Copy Repair Command`
- `ripr: Agent Handoff - Copy Packet Command`
- `ripr: Agent Handoff - Copy Brief Command`
- `ripr: Verify After Test - Copy After Snapshot Command`
- `ripr: Verify After Test - Copy Verify Command`
- `ripr: Review Result - Copy Result Record Command`
- `ripr: Write Targeted Test - Open Best Related Test`
- `ripr: Open Settings`
- `ripr: Copy Top Repair Packet`
- `ripr: Copy Verify Command (Top Repair Packet)`
- `ripr: Copy Result Record Command (Top Repair Packet)`
- `ripr: Open Report`
- `ripr: Show Main Analysis Limit`
- `ripr: Show Result Record Status`
- `ripr: Show Repair Attempt Status`
- `ripr: Copy Result Record Command (Result Record Status)`
- `ripr: Open Repair Attempt History`
- `ripr: Show Repair Route Summary`

</details>

The editor context menu for Rust and preview languages contributes a single
**ripr** submenu (`Copy Repair Packet at Cursor`, `Show Status`, and
`Show Main Analysis Limit`) so the top-level context menu stays uncluttered.
Actions that need a diagnostic payload remain code-action-only. Default
shortcuts are `Ctrl+Alt+R` for Show Status, `Ctrl+Alt+P` for Copy Top Repair
Packet, and `Ctrl+Alt+Shift+P` for Copy Repair Packet at Cursor; use `Cmd`
instead of `Ctrl` on macOS. All are configurable.

## Preview Limitations

The development extension uses a universal VSIX and a matching native server.
It does not auto-install Rust tooling, run mutation tests, apply edits, or enable
unsaved-buffer analysis by default. Rust repair requires a complete supported
route. Other languages have separate preview conditions; see
[Support tiers](https://github.com/EffortlessMetrics/ripr/blob/main/docs/status/SUPPORT_TIERS.md).

## Remote / Web support

For Remote-SSH, containers, and WSL, install the extension on the remote
workspace host. The server runs where the workspace lives; a local-only install
does not analyze the remote workspace.

Browser-only VS Code (`vscode.dev` or `github.dev`) is not supported. The extension
requires a native server process and does not activate in virtual workspaces.

## Coexisting with rust-analyzer

rust-analyzer provides language and compiler feedback. ripr examines whether
related tests appear to check the behavior changed in your diff. Both can appear
in Problems; filter by the `ripr` source label to see only ripr findings.

ripr does not suppress, rewrite, or merge rust-analyzer diagnostics. Disabling
one tool does not disable the other. There is no client-side de-duplication
setting; report confusing overlaps with a small example.
