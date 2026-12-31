# Editor Extension

Use the RIPR extension in VS Code to inspect saved-workspace changes, understand
one focused test gap or named limitation, and copy a bounded next action. The
extension presents static evidence; it does not edit source, generate tests, run
mutation testing, execute project verification, or make merge decisions.

## Install

For an ordinary editor install, use either public extension registry:

- [VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=EffortlessMetrics.ripr): install `EffortlessMetrics.ripr`.
- [Open VSX](https://open-vsx.org/extension/EffortlessMetrics/ripr): install `EffortlessMetrics.ripr`.

The released extension normally resolves a matching server without a separate
`cargo install ripr` step. A local VSIX can be built and installed for
source-development smoke testing; offline, pinned, and controlled server paths
remain available under [Package and server details](#package-and-server-details).

## First Useful Editor Path

1. Install the extension and open the repository workspace.
2. Save the files you want RIPR to analyze. The current model analyzes saved
   workspace state, not unsaved editor buffers.
3. Run `ripr: Show Status`. It names the selected workspace root, server source,
   analysis state, enabled languages, and the next safe action.
4. Let analysis refresh, or run `ripr: Refresh Full Analysis`. Use
   `ripr: Restart Server` after changing server or startup settings.
5. Open Problems and hover a RIPR diagnostic to inspect the changed behavior,
   related test, missing discriminator, or static limitation.
6. Use the bounded action that is actually offered: open the best related test,
   copy a targeted-test brief or repair packet, copy verification/receipt
   guidance, or refresh/diagnose setup when no repair is safe.
7. Make the focused test or fixture edit yourself, run the repository's normal
   verification outside the extension, and retain any RIPR before/after receipt
   separately from the project test result.

The useful result is not always a repair command. Status may report:

- one current actionable gap;
- no focused test gap found under the available evidence;
- stale analysis because a relevant buffer has unsaved edits;
- a limited or preview-language result with a named static boundary;
- an unavailable or failed server/analysis state with a recovery action; or
- a wrong-root, malformed, or stale artifact that was refused.

An empty Problems panel is not proof that testing is complete. Read
`ripr: Show Status` before interpreting absence as a clean result.

### Trust Boundary

Editor diagnostics and actions are advisory, saved-workspace static evidence.
They do not grant source-edit authority, execute a copied command, run mutants,
establish runtime test adequacy, choose a gate result, or approve a merge.
TypeScript, JavaScript, and Python remain preview surfaces within their
published limits; an installed adapter does not imply Rust parity.

VS Code Workspace Trust is enforced by the extension, not by the server. In an
untrusted workspace the extension does not resolve, download or start a server.
`ripr: Restart Server` and the automatic restart after a crash meet the same
check, so no server is running to analyze the workspace or offer a command. The
server itself has no trust input: `ripr lsp` serves any client that starts it,
and another editor's client has to apply its own trust rule before it does. The
extension's `untrusted start and restart perform zero resolver, process,
watcher, or client work` test
([workspace_trust_runtime.test.ts](../editors/vscode/test/suite/workspace_trust_runtime.test.ts))
and `a crash retry starts no server once the workspace is not trusted` test
([crash_recovery.test.ts](../editors/vscode/test/suite/crash_recovery.test.ts))
check this.

For the shortest install-to-first-PR walkthrough, see
[Editor install to first PR](EDITOR_INSTALL_TO_FIRST_PR.md). For the local
install-to-receipt loop, see
[Editor first run to first receipt](EDITOR_FIRST_RUN_TO_FIRST_RECEIPT.md). For
the local actionable queue, current repair packet, and repo map, see
[Editor actionable gap queue](EDITOR_ACTIONABLE_GAP_QUEUE.md). For
the handoff from receipt to `start-here` packet, see
[Editor first-pr bridge workflow](EDITOR_FIRST_PR_BRIDGE_WORKFLOW.md). For
the diagnostic-to-gap-state repair loop, see
[Editor gap cockpit workflow](EDITOR_GAP_COCKPIT_WORKFLOW.md). For the older
saved-workspace seam walkthrough, see
[Editor evidence workflow](EDITOR_EVIDENCE_WORKFLOW.md). For the plain-language
to internal vocabulary bridge, see [Terminology](TERMINOLOGY.md). For
preview-language static-limit labels, see [Static limits](STATIC_LIMITS.md).

## Package and Server Details

The VS Code extension is a separate artifact from the Rust crate:

```text
Rust crate:
  ripr

VS Code extension:
  EffortlessMetrics.ripr

Open VSX extension:
  EffortlessMetrics.ripr
```

The extension is a universal VSIX preview client. It does not yet publish
platform-specific VSIXs with bundled native binaries.

### Activation

The extension starts when a Rust, TypeScript, JavaScript or Python file opens,
when one of its commands runs, or when a workspace folder root holds a project
marker it can analyze: `Cargo.toml`, `ripr.toml`, a Python marker
(`pyproject.toml`, `setup.py`, `setup.cfg`, `requirements.txt`, `pytest.ini`,
`tox.ini`, `noxfile.py`), or a TypeScript marker (`tsconfig.json`,
`jsconfig.json`, `deno.json`, `deno.jsonc`). The activation list and the
markers the extension checks at a folder root before starting analysis are the
same set.

A project below the root also starts analysis when one of its files opens:
`Cargo.toml`, `pyproject.toml`, `setup.py`, `setup.cfg`, `pytest.ini`,
`tsconfig.json`, `jsconfig.json`, `deno.json` or `deno.jsonc` up to three
folders down (for example `backend/Cargo.toml` or `packages/app/tsconfig.json`).
Hidden folders and `target`, `node_modules`, `vendor`, `dist`, `build`, `venv`,
`env`, `site-packages` and `__pycache__` are not searched, and the search stops
after 512 folders read. With no marker at either level the extension stays idle:
the status bar reads `ripr: no project found`, and clicking it starts the server
anyway. `ripr: Show Status` and `ripr: Diagnose Setup` name the open folder and
the markers looked for. A `package.json` alone does not start the server
automatically (#20403).
The server enables TypeScript by default for such a project only one folder
down, or two folders down under a workspace container such as `packages/`; for a
deeper one, set `languages.enabled` in `ripr.toml` (#16340).

A Python package added below the root while the editor is open, such as
`libs/a/pyproject.toml`, turns Python on without a restart unless `ripr.toml`
sets `languages.enabled` (#22083).

Starting the server and enabling TypeScript are separate decisions. Without
a root `ripr.toml`, a TypeScript project marker (`tsconfig.json`,
`jsconfig.json`, `deno.json` or `deno.jsonc`) alone can enable TypeScript at
the root, in a direct child, or in an eligible package directly under the
root's `packages/`, `apps/`, `libs/` or `libraries/`. For example,
`packages/api/tsconfig.json` or `services/deno.json` can enable TypeScript. A
deeper marker such as `services/api/tsconfig.json` still starts the server.
When such a marker triggers startup, the ripr output channel explains the
marker depth limit. TypeScript source under `services/src/`, for example, can
independently enable analysis. Check **ripr: Show Status** for the enabled
languages. If TypeScript is missing, add `"typescript"` to `[languages] enabled`
in the root `ripr.toml` and run **ripr: Restart Server**.

When `ripr.server.version` is empty, the expected server version is the
extension's own version from its manifest.

### Server Resolution

On activation, the extension resolves the server in this order and records the
selected source in the `ripr` output channel:

```text
1. ripr.server.path
2. bundled server binary, if present
3. downloaded cached server binary
4. ripr on PATH, when ripr.server.version is empty, automatic download is enabled, and its version is not older than the expected server version (before any download)
5. verified first-run download from GitHub Releases
6. ripr on PATH, when ripr.server.version is set, automatic download is off, or the download failed
7. actionable error
```

A compatible `ripr` already on `PATH` therefore avoids a network call on first
use; pin `ripr.server.version` to prefer the managed release instead.

Normal Marketplace and Open VSX installs should not require Cargo. For offline,
pinned, or controlled environments, manual installation remains available:

```bash
cargo install ripr
```

Set `ripr.server.path` when the server should come from an explicit executable.
A source-built extension needs a compatible source-built or explicitly pinned
server; do not assume an unreleased matching server is publicly downloadable.

### Source Location and Local VSIX

The extension source lives at:

```text
editors/vscode/
```

This directory is intentionally outside the Cargo workspace. It is a Node/VS
Code extension package, not a Rust package.

For a local VSIX smoke, use Node 24 or later and npm 11 or later. These are
source-build tools, not the extension-host runtime compatibility declared by
`engines.vscode`. The package manifest pins `npm@11.21.3` through
`packageManager`, and `editors/vscode/.npmrc` makes unsupported Node/npm
versions fail as engine errors; run `corepack enable npm` once so plain
`npm ci` uses the pinned npm.

Then `cd editors/vscode` and run `npm ci` and `npm run compile` before
`npm run package`, then install `editors/vscode/dist/ripr-VERSION.vsix`,
replacing `VERSION` with the package version. `npm run package` does not
compile the extension; in a fresh checkout it stops with
`Extension entrypoint(s) missing` until `npm run compile` has built `out/`.

### Managed Download Integrity

Managed downloads are admitted to the cache only after a unique sibling
staging directory has passed manifest-version, archive-digest, executable
probe, executable-digest, and completed-receipt validation. Promotion to the
version/target cache path is an atomic rename guarded by a per-version/target
install lock, so concurrent extension hosts converge on one completed install
and interrupted installs are not launch candidates. A failed install of a new
version does not disturb an already completed prior version.

The receipt records local installation integrity; it is not a release
provenance attestation. Producer-owned provenance verification remains a
separate supply-chain boundary.

## Settings

- `ripr.server.path`: explicit path to the `ripr` executable. Empty by default.
  Use the full path; a leading `~` means your home directory (for example
  `~/.cargo/bin/ripr`). A relative path such as `./target/debug/ripr` is
  refused, because it would not be resolved against the workspace folder. On
  Windows the full path starts with a drive letter, a colon and a separator,
  or with a UNC root; `C:ripr.exe` and `\tools\ripr.exe` are refused the same way. A
  bare command name is looked up on `PATH`.
- `ripr.enabled`: enables saved-workspace diagnostics, hovers, status, and code
  actions. Defaults to `true`; set it to `false` to hide the main status-bar
  item and skip starting the language server. `ripr: Show Status` still names
  the disabled state.
- `ripr.server.args`: arguments used to start the language server. Defaults to
  `["lsp", "--stdio"]`.
- `ripr.server.autoDownload`: automatically download a matching server when
  needed. Defaults to `true`.
- `ripr.server.version`: pinned server version, in full, such as `0.11.0`. Empty
  means match the extension version. Any other value (`latest`, `0.11`) starts no
  managed server; ripr names the setting and says how to fix it.
- `ripr.server.downloadBaseUrl`: the `https://` address of the folder that
  holds the ripr release files, for an internal mirror. Give the folder, not
  the manifest file. Empty uses GitHub Releases. A value that is not a plain
  `https://` folder address skips the managed download, and the
  unavailable-server message names the setting and what is wrong with it.
- `ripr.check.mode`: preferred editor check mode for LSP diagnostics and
  context commands. Defaults to `inherit`, which uses `ripr.toml`
  `analysis.mode`, or `draft` when it sets none.
- `ripr.baseRef`: Git base ref used by LSP diagnostics and context commands.
  Empty by default, which resolves the repository's default branch like
  `ripr check`: `origin/HEAD`, then `origin/main`, `origin/master`, `main`,
  `master`. If none resolves, the status bar asks you to set this to the branch
  to compare against.
- `ripr.includeUnchangedTests`: include unchanged tests as static evidence.
  Defaults to `inherit`, which uses `ripr.toml`
  `analysis.include_unchanged_tests`, or on when it sets none.
- `ripr.seamDiagnostics`: publish repository seam diagnostics in addition to
  diff-derived findings. Defaults to `inherit`, which uses `ripr.toml`
  `lsp.seam_diagnostics`, or on when it sets none. Takes effect only with
  `ripr.diagnosticProfile` set to `full`, and runs on
  `ripr: Refresh Full Analysis` rather than on open or save (#17338).
- `ripr.diagnosticProfile`: `actionable` publishes only producer-backed
  bounded routes; `full` keeps audit and debug visibility. Defaults to
  `inherit`, which uses `ripr.toml` `lsp.diagnostic_profile`, or `actionable`
  when it sets none.
- `ripr.gitTimeoutMs`: deadline for each git invocation in the server's refresh
  path. Defaults to `30000`.
- `ripr.refreshDeadlineMs`: deadline for one whole refresh attempt; an attempt
  that exceeds it is dropped fail-closed. Defaults to `600000`.
- `ripr.trace.server`: language-server trace setting.

The extension passes `ripr.baseRef`, `ripr.check.mode`,
`ripr.includeUnchangedTests`, `ripr.seamDiagnostics`, and
`ripr.diagnosticProfile` to the language server as initialization options, and
serves those five plus `ripr.gitTimeoutMs` and `ripr.refreshDeadlineMs` through
`workspace/configuration`. `ripr.check.mode`, `ripr.includeUnchangedTests`,
`ripr.seamDiagnostics` and `ripr.diagnosticProfile` are forwarded only when a
user, workspace or folder setting sets them to a value other than `inherit`,
so `ripr.toml` `[analysis]` and `[lsp]` values apply otherwise. Changing
`ripr.enabled`, `ripr.server.*`, `ripr.check.mode`, or `ripr.baseRef` restarts
the client so the next diagnostic refresh uses the new configuration. A change
made while such a restart is still starting the server is followed by one more
restart, so the last value saved is the one in use. A window that is idle
because it holds no project stays idle when one of these settings changes, or
when a folder without a project is added to it.
`ripr.trace.server` applies live. The server re-reads the other keys without a
restart.

## Status and Staleness

The status bar item and `ripr: Show Status` command name the current
saved-workspace state using user-readable copy. The underlying JSON keeps
stable internal status IDs so editor automation and tests stay deterministic.
`ripr: Show Status` also prints the workspace root, resolved server source and
command, editor selector set, enabled languages reported by the last server
refresh, and the next safe action for the current state. This is the first
place to check when no diagnostics appear.

- disabled by `ripr.enabled = false` (main status-bar item hidden; `ripr: Show Status` still names it)
- workspace unresolved (main status-bar item stays visible as `ripr: open workspace`)
- server unavailable (main status-bar item stays visible as `ripr: server missing`; clicking it runs `ripr: Show Status`)
- server found but unable to serve (`ripr: server failed`; the tooltip says why)
- analysis queued
- analysis running
- analysis complete (ripr-flagged changes present)
- no enabled languages (`[languages] enabled = []`)
- no focused test gap found (internal status ID: `no-actionable-seam`)
- actionable gap available from a trusted gap artifact
- already observed, with no local repair action needed
- preview adapter unavailable in the current server binary
- wrong-root, malformed, or unsupported gap artifact ignored
- stale because a Rust or preview-language buffer has unsaved edits
- analysis failed

When `target/ripr/reports/first-useful-action.json` already exists in the
workspace, the status item and `ripr: Show Status` also project its top action,
selected seam, missing discriminator, target, related test, verify command,
receipt command, warnings, fallback, and static-evidence limits. The extension
only reads that existing report, and ignores reports whose `root` does not match
the open workspace. It does not run `ripr first-action`, add new diagnostics,
edit source, generate tests, call providers, run mutation testing, or make gate
decisions.

The LSP model remains saved-workspace only. When a Rust buffer is dirty, the
extension keeps stale status visible, including when a first-useful-action
report is present, so diagnostics are not presented as fresh evidence for
unsaved text. Saving or closing the Rust buffer clears the stale marker and
queues the next saved-workspace refresh.

Preview-language static limits should be read before action language in hover
and status text. A static limit names what RIPR could not safely infer from
syntax-first evidence; it does not mean the editor ran mutation testing, edited
source, generated a test, or made the finding policy-eligible.

When gap cockpit artifacts are present, status and actions stay fail-closed:
wrong-root, stale, malformed, disabled-language, unavailable-adapter, and
out-of-workspace related-test states suppress repair actions and leave status
inspection or refresh as the safe next step.

When first-pr packet artifacts are present, `ripr: Show Status` and
`ripr: Diagnose Setup` can project the packet state from:

```text
target/ripr/reports/start-here.{json,md}
target/ripr/first-pr/start-here.{json,md}
```

The editor validates the JSON packet before showing stronger first-pr actions.
Missing, stale, wrong-root, malformed, unsupported, path-unsafe, and
command-unsafe packets fail closed: repair, verify, receipt, and packet-copy
claims are suppressed, while refresh, setup diagnosis, or first-pr regeneration
guidance remain safe. A found packet is advisory and does not prove merge
readiness, runtime adequacy, mutation coverage, policy eligibility, or gate
status.

When actionable-gap queue artifacts are present, `ripr: Show Status` can
project the queue from:

```text
target/ripr/reports/actionable-gaps.json
target/ripr/reports/actionable-gaps.md
```

The editor validates typed JSON fields before offering queue actions. The queue
surface can name the top actionable gap, report-only groups,
static-limit-only groups, receipt state, first-pr state, and the next safe
action. Missing, stale, wrong-root, malformed, unsupported, path-unsafe,
command-unsafe, disabled-language, unavailable-adapter, receipt-mismatched,
first-pr-mismatched, and static-limit-only states fail closed: repair packet
actions are suppressed, while refresh, Diagnose Setup, or regeneration guidance
remain safe. See [Editor actionable gap queue](EDITOR_ACTIONABLE_GAP_QUEUE.md)
for the workflow and non-claims.

## Defaults-First Stance

The editor surface follows the defaults-first adoption contract in
[RIPR-SPEC-0009](specs/RIPR-SPEC-0009-defaults-first-adoption.md): diagnostics,
hovers, targeted-test briefs, context packets, best related-test navigation,
and refresh status should be discoverable without forcing users to understand
every report artifact first.

The current LSP model remains saved-workspace analysis. Unsaved-buffer overlays
are not enabled by default. The defaults-first target is useful bounded editor
feedback without requiring `ripr init`: saved-workspace diagnostics, hovers,
briefs, related-test navigation, and refresh status are available through
built-in defaults. `ripr init` is optional; when a team commits `ripr.toml`,
that repo policy makes the same defaults explicit and reviewable, or tunes them
quieter.

## Commands

The `ripr: Get Started` walkthrough (Command Palette, `Welcome: Open
Walkthrough...`) covers trusting the workspace, opening a Rust file, checking
that the server started with `ripr: Diagnose Setup`, reading the first
finding, and acting on it.

The Command Palette lists only Restart Server, Refresh Full Analysis, Select
Workspace Root, Show Output, Show Status, Diagnose Setup, Start or Continue
Repair, Copy Repair Packet at Cursor, Open Settings and Show Main Analysis
Limit. The other titles below are contributed commands hidden from the
palette. The agent-command, suggested-assertion, test-brief and
open-related-test commands need a diagnostic's payload: run them from its code
actions (Quick Fix), not from a key. The other hidden commands, such as the
queue and First PR commands, can be assigned a key in Keyboard Shortcuts (Copy
Top Repair Packet already has `Ctrl+Alt+P`).

- `ripr: Restart Server`
- `ripr: Refresh Full Analysis`
- `ripr: Select Workspace Root`
- `ripr: Show Output`
- `ripr: Show Status`
- `ripr: Show Repair Attempt Status`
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
- `ripr: Verify After Test - Copy Before Snapshot Command`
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
- `ripr: Copy Result Record Command (Result Record Status)`
- `ripr: Open Repair Attempt History`
- `ripr: Show Repair Route Summary`

### Inspect Test Gap - Copy Context

The `ripr: Inspect Test Gap - Copy Context` command (command ID
`ripr.copyContext`) first attempts to collect context through the running LSP
server via `workspace/executeCommand` with `ripr.collectContext`. If the server
has a matching analysis snapshot, it returns a JSON context packet directly.
If the LSP command is unavailable or returns no result, the extension falls
back to shelling out to the `ripr` CLI (`ripr context --at <selector> --json`).
When the cursor line has no finding, the command says so and names the lines of
the file that have one; this is not reported as a failure.

The diagnostic-scoped commands (targeted test, agent handoff, verify and
related-test navigation) normally run from a diagnostic's Quick Fix. Run from
the Command Palette, each takes what the cursor line's Quick Fix offers (Open
Best Related Test also accepts the line's CodeLens), asks which one when there
are several, and says so when there is none.

The code action `Inspect finding: copy details as JSON` includes `finding_id` and
`probe_id` from the diagnostic data so the server can resolve the finding
without re-running workspace analysis.

### Start Current Repair

In the Command Palette, run `ripr: Start or Continue Repair`. When no repair
attempt is live and the nearest Rust gap has an enabled repair start, it runs
`ripr agent repair ... --phase before`, which records an attempt under
`target/ripr/`, and opens the related test if there is one; otherwise it does
what this section describes. When the attempt it selects is live, it runs the
after phase for that attempt instead. It does not run your test.

The `ripr: Start Current Repair` command is editor-side orchestration over the
current projected gap. It selects the `ripr` gap or seam diagnostic that
contains the cursor, or else the nearest one, asks the LSP for the existing code actions at that diagnostic range, and runs
one of those already-bounded actions. It does not read report files, parse hover
text, rerun hidden analysis, generate tests, edit source, or change gate
authority.

When a current repair is available, the command offers the same actions exposed
on the diagnostic: copy the first repair packet, copy the gap repair packet,
open the best related test, copy the verify command, copy the receipt command,
or copy a static-limit note. On a TypeScript/JavaScript or Python finding that
is ready for repair, it copies the repair instructions for an AI agent instead.
For an enabled repair start it runs the before
phase instead of only copying the command. When the server lists the start (or the repair
packet) disabled, the command shows the server's reason instead. For example,
while the production change is uncommitted it names the commit step to run
first (#13636). With `ripr.diagnosticProfile` set to `full` and spot
diagnostics on, a save runs the quick analysis, which skips repair spots
until a full refresh, so a gap finding has no start yet; the command then
says to run **ripr: Refresh Full Analysis** instead of reporting that no
gap is near the selection. Under the default `actionable` profile (or with
spot diagnostics off) no repair spots are built at all. When the cursor is
on the finding's line and its diagnostic names a fix-site test (its "Fix
site: related test" row), the command opens that test, then runs that
finding's copy-context action, and says in one line that a guided repair
start needs `ripr.diagnosticProfile` `full` with `ripr.seamDiagnostics` on
(#21633). Both steps are bound to that one finding, not to a code lens or
another finding on the line. It runs no repair command and edits nothing.
When the nearest finding is on another line, has no fix-site test, or the
test cannot be opened, nothing is copied and the command names the setting
instead: set `ripr.diagnosticProfile` to
`full` (with `ripr.seamDiagnostics` on), then run
**ripr: Refresh Full Analysis**. A gap or spot diagnostic on another line
of the file does not take the command away from a finding on the cursor
line: that finding's own start (its TypeScript repair instructions, or the
fix-site test above) is tried first, and the nearest gap or spot is used
only when the finding has none or its fix-site test could not be opened
(the command then acts on that gap or spot instead of naming the setting).
A gap or spot on the cursor line keeps priority (#23060). If only refresh/setup actions are available and the
server names no reason, the command reports that no current bounded repair
action is available.

When a saved test makes a gap `exposed`, its diagnostic stops being shown. The
extension then shows one message naming the gap as now exposed (static
evidence: a test appears to observe the changed behavior) and lists it in the
status detail, so the diagnostic does not just vanish (#13636).

### Actionable Gap Queue Actions

When `target/ripr/reports/actionable-gaps.json` validates for the current
workspace, the extension can expose two queue-oriented commands:

- `ripr: Copy Current Repair Packet`: copies one bounded work order for the
  top validated actionable gap. The packet includes Task, Context, Repair,
  Verification, Receipt, Stop conditions, and Do not do sections.
- `ripr: Copy Repo Gap Map`: copies read-only orientation over actionable,
  report-only, static-limit-only, preview, receipt, first-pr, and no-action
  states.

These commands use typed fields such as `canonical_gap_id`, `language`,
`language_status`, `gap_state`, `repair_route`, `related_test`,
`verify_command`, `receipt_command`, `receipt_movement`, `confidence_basis`,
artifact freshness, and workspace root. They do not parse Markdown prose to
decide actionability.

The current repair packet is suppressed unless the queue item has a current
workspace match, repair route, safe verify command, receipt command or path,
workspace-local paths, fresh artifacts, and no blocking static limit. The repo
gap map remains orientation only and must not imply gate pass/fail, merge
readiness, runtime proof, mutation proof, coverage adequacy, or policy
eligibility.

### Seam Code Actions

With default settings a diagnostic offers copy-context (for findings) and
refresh, plus a repair start listed disabled with the setting to change. The
actions below need `ripr.diagnosticProfile` set to `full` and a
**ripr: Refresh Full Analysis**. When seam diagnostics are enabled and a
diagnostic carries `seam_id`, the LSP server can provide seam-aware code
actions:

- `Inspect Test Gap - Copy Context`: copies the server-owned agent seam packet
  for the selected test gap through `ripr.collectContext`.
- `Write targeted test: copy brief`: copies a plain-language work order for
  adding one focused test from the same seam packet guidance.
- `Start repair: copy repair command`: copies
  `ripr agent repair --root <workspace-root> --seam-id <id> --phase before` through
  `ripr.copyAgentRepairCommand`, the start of a retained repair attempt for
  the selected seam. It leads the agent-loop actions.
- `Agent handoff: copy packet command`: copies the `ripr agent packet` command
  for the selected seam.
- `Agent handoff: copy brief command`: copies the `ripr agent brief --seam-id`
  command for the selected seam.
- `Before adding the test: copy before-snapshot command`: copies the
  `ripr pilot` command that writes `target/ripr/pilot/repo-exposure.json`, the
  before snapshot the verify command reads. Run it before editing the test. On
  a workspace past pilot's size limits, verify refuses the cut snapshot and
  names how to regenerate it.
- `Verify after test: copy after-snapshot command`: copies the
  `ripr check --format repo-exposure-json` after-snapshot command for the
  current mode.
- `Verify after test: copy verify command`: copies the `ripr agent verify`
  command that compares the pilot before snapshot to the after snapshot.
- `Review result: copy receipt command`: copies the `ripr agent receipt`
  command for the selected seam.
- `Agent handoff: copy repair card`: copies the seam's repair card as JSON.
- `Write targeted test: copy suggested assertion`: copies a concrete assertion
  suggestion from the seam packet.
- `Write targeted test: open best related test`: opens the strongest related
  test to imitate when one is available, then falls back to the
  highest-confidence related test.
- `Refresh Analysis - Saved Workspace Check`: asks the LSP server to refresh
  diagnostics with `ripr.refresh`.

The repair-start, targeted-test, assertion, and related-test actions are
conditional. `Start repair: copy repair command` is shown only when
`ripr agent repair` would accept the seam (while tracked source files are
uncommitted it is listed disabled with the commit command to run first,
#13636): it passes the fail-closed
repair-packet flip (RIPR-SPEC-0087 §8) and its recommended test file is a test
surface, or is the seam's own source file with exactly one governed inline
`#[cfg(test)]` module that the repair is confined to. Any other seam (for
example, one whose oracle path is cross-language unresolved, or one whose
related test is in a source file with no single governed inline test module)
gets no repair start in the action list, hover, or evidence-context packet,
and the remaining handoff, verify, and receipt actions stay as they were.
`Write targeted test: copy brief` is shown only when the seam has related-test
context or a concrete assertion suggestion.
`Write targeted test: copy suggested assertion` is shown only when the seam has
a concrete assertion suggestion, and `Write targeted test: open best related
test` is shown only when the current analysis snapshot can resolve a related
test location. Refresh remains available even when no diagnostic is selected.

The agent-loop copy commands name the selected workspace root. They use
`--root <workspace-root>` (the absolute path, shell-quoted when it needs it)
instead of the portable `--root .`, and a stdout redirect is anchored under
that root, so a pasted command reads and writes the open workspace from any
terminal directory. The server process directory is never used as the root.
Relative `--before`, `--after` and `--verify-json` paths are resolved
under `--root`; they are the same `target/ripr/pilot` and `target/ripr/agent`
artifact paths the operator cockpit and generated CI workflow use. If
a diagnostic is stale and its `seam_id` no longer maps to the current analysis
snapshot, the LSP does not emit agent-loop copy actions; refresh analysis first.

To run the copied chain by hand, run the copied before-snapshot command before
you edit the test. It writes `target/ripr/pilot/repo-exposure.json` and creates
the directory the after-snapshot command writes into. Both snapshots must be
taken with the same `--base`; `agent verify` rejects snapshots with different
bases as incomparable, including a `ripr pilot` snapshot compared with a
`--base` snapshot. The repair start (`ripr agent repair ... --phase before`,
then `ripr continue`) takes both snapshots itself.

### Gap Cockpit Actions

When a diagnostic maps to a trusted gap or evidence artifact, the LSP server can
also project repair-oriented actions. These actions use typed diagnostic and
artifact fields such as gap identity, language status, related-test path,
repair route, static-limit kind, verify command, and receipt command. They do
not parse prose to decide what is safe.

Gap cockpit actions remain conditional:

- `Write targeted test: open best related test` appears only for a
  workspace-local related test in the current language. With the TypeScript
  preview enabled, VS Code can open related tests in `.ts`, `.tsx`, `.mts`,
  `.cts`, `.js`, `.jsx`, `.mjs`, and `.cjs` files.
- `ripr: Start Current Repair` only dispatches to the repair actions already
  produced for the current or nearest gap diagnostic.
- `Inspect Test Gap - Copy Context` and repair-packet actions appear only when
  gap identity and repair route exist.
- `Write targeted test: copy brief` appears only when there is enough evidence
  to describe one focused test.
- verify and receipt copy actions appear only when the command payloads match
  the current workspace contract.
- static-limit notes appear only when a limit is present.
- refresh remains the safe fallback when the server is available.

Stale, wrong-root, malformed, disabled-language, unavailable-adapter, and path
escape states suppress repair actions. The editor may explain the state in
status or hover, but it should not offer an unsafe packet.

### First-PR Packet Actions

First-pr packet actions bridge the local repair loop to the PR-facing
`start-here` packet. They consume existing packet artifacts only; the editor
does not run `ripr first-pr`, publish PR comments, compose generated CI
summaries, or decide gate state.

The command set is:

- `ripr: First PR - Open Packet`: opens the workspace-local Markdown packet
  when the JSON packet validates and the Markdown path exists.
- `ripr: First PR - Copy Summary`: copies an advisory summary for safe found
  packet states.
- `ripr: First PR - Copy Repair Packet`: copies a bounded work packet only when
  the current diagnostic identity matches the packet gap identity.
- `ripr: First PR - Copy Verify Command`: copies the validated verify command
  for the matching current diagnostic.
- `ripr: First PR - Copy Result Record Command`: copies the validated receipt command
  for the matching current diagnostic.
- `ripr: First PR - Copy Steps to Regenerate Packet`: copies guidance for missing,
  stale, blocked, or no-action packet states without running the command.

The diagnostic-scoped actions match typed fields such as `canonical_gap_id` and
`gap_id`; they do not infer identity from hover or Markdown prose. Treat
preview-language first-pr packets as preview evidence: syntax-first, advisory,
static-limit bounded, and not Rust-level confidence.

## Missing Server Behavior

If no usable server can be resolved, the extension shows:

```text
ripr server is not available: <cause>. <guidance>
```

When the failure is a missing binary, `<guidance>` is the install remedy:

```text
Install with cargo install ripr or set ripr.server.path (ripr.server.downloadBaseUrl for a mirror).
```

With `ripr.server.autoDownload` set to `false`, that missing-binary remedy
instead reads
`Enable ripr.server.autoDownload, install with cargo install ripr, or set ripr.server.path.`

Download, HTTP, checksum, and manifest failures use diagnostic/retry
guidance instead of `cargo install ripr`.

When the download never reached its host (no DNS answer, a refused or dropped
connection, or the 30-second fetch timeout), the message says so and names the
offline route: check the network connection and retry (behind a proxy, set VS Code
`http.proxy` and keep `http.proxySupport` on), or set
`ripr.server.path` to a `ripr` binary already on the machine
(`ripr.server.downloadBaseUrl` for a mirror).

Actions depend on the resolution failure kind.

Missing binary:

- Open Settings
- Copy Diagnostic
- Copy Install Command
- Retry

Download, HTTP, checksum, or manifest failure:

- Open Settings
- Copy Diagnostic
- Show Output
- Retry

Copy Install Command is not offered for download, HTTP, checksum, or
manifest failures: `cargo install ripr` does not repair those. A resolved
binary that fails to start is a separate `ripr: server failed` status and
uses Show Output (#8587).

The same status covers a server file that was found but failed its checks
before launch: it is not executable, could not start, exited, did not respond,
is not a ripr language server, or is not LSP compatible. When it passed
`--version` with a different release than the extension expects, the message
names both versions. `ripr: Show Output` includes the first 2,000 characters
the server wrote to stderr. `ripr: server missing` means no server was found.

The extension does not auto-install Rust or Cargo. It only downloads verified
release archives when `ripr.server.autoDownload` is enabled.

## Local Gates

Use the source-build toolchain above (Node 24 or later, npm 11 or later;
`corepack enable npm` selects the pinned npm). The `compile`, `package` and
`test:e2e` scripts run `cargo xtask`, so the Rust toolchain is also needed:

```bash
cd editors/vscode
npm ci
npm run compile
npm run package
npm run test:e2e
VERSION=0.11.0
code --install-extension "dist/ripr-${VERSION}.vsix" --force
```

Manual smoke:

```text
Open a Rust workspace with Cargo.toml.
Confirm the extension activates.
Open the ripr output channel.
Confirm the resolved server source is logged.
Confirm ripr lsp --stdio starts.
Confirm diagnostics can arrive from saved-workspace analysis.
Confirm hover evidence, `Write targeted test: copy brief`, and
`Write targeted test: open best related test` are available on seam diagnostics
when the analysis snapshot includes the required data.
Confirm missing-server state gives the documented actionable message.
Confirm Restart Server, Show Output, and Open Settings work.
```

## Diagnostic Refresh Model

The preview LSP server currently analyzes the saved workspace diff. It stores
open document text for future hover/actions work, but unsaved edits are not yet
used as analyzer overlays.

Diagnostics refresh when a document opens, when a document is saved, or when the
`ripr.refresh` LSP command runs. Text changes update server document state but
do not trigger full workspace analysis until the change is saved or refreshed
explicitly.

The server logs refresh lifecycle messages to the LSP output stream. A normal
refresh logs when analysis starts and when it completes. Completion logs include
the refresh duration, total diagnostic count, finding count, seam diagnostic
count, published file count, and cleared file count. If a newer refresh
supersedes an older one, the older result is not published.

On Linux, the server rereads a file on a network or FUSE mount (NFS, SMB/CIFS,
sshfs and similar) every time it compares the file with the saved disk copy,
because that file's timestamps come from another machine's clock and can't
show a change reliably (#12170). Windows always rereads the file, so nothing
there can lag. On macOS and BSD the server can't yet tell a network mount from
a local disk, so it uses the same local-clock check for both. If a workspace
on a network mount there is edited from another machine, a diagnostic can lag
until the file is saved again or `ripr.refresh` runs.

Refresh failures clear previously published diagnostics and log a warning with
the failure reason. Normal refreshes and one-off failures do not show user-facing
popups; the output stream is the intended place to inspect refresh state.

## Diagnostic Data

LSP diagnostics include a stable JSON `data` payload for editor commands:

```json
{
  "schema_version": "0.1",
  "finding_id": "probe:src_pricing.rs:predicate:76d6a745",
  "probe_id": "probe:src_pricing.rs:predicate:76d6a745",
  "classification": "weakly_exposed",
  "probe_family": "predicate",
  "confidence": 0.75,
  "source_range": {
    "file": "src/pricing.rs",
    "line": 88,
    "column": 1
  }
}
```

This is a subset: the payload also carries fields such as `canonical_gap_id`
and `diagnostic_id`. Treat the ids as opaque strings.

Diagnostics remain advisory. By default (`[severity.findings]`),
`weakly_exposed`, `reachable_unrevealed`, `no_static_path` and
`infection_unknown` findings render as warnings; `exposed`,
`propagation_unknown` and `static_unknown` are informational. A warning is
lowered to information when the analysis run is not `full` (for example a
limited or deferred run), and for preview-language findings and findings that
carry a static limit.

## Hover Content

When the cursor is on a diagnostic range and a matching analysis snapshot is
available, the hover renders evidence-rich finding content. This is the hover
for the weak boundary finding in `examples/rust-discount-threshold`:

```text
**ripr** finding: weak

Missing check: `subtotal == DISCOUNT_THRESHOLD`. Add boundary tests for below, equal, and above the changed threshold with exact assertions.

## RIPR Evidence
* reach yes: Related tests appear to reach discounted_total: above_threshold_is_discounted, below_threshold_is_unchanged
* infection weak: Related tests contain input values, but the equality-boundary check is missing
* propagation yes: Changed behavior appears to influence returned value: subtotal - 500
* observation yes: A related test observes a value or effect near the changed behavior
* missing check: `subtotal == DISCOUNT_THRESHOLD`; related oracle: Strong oracle found: exact value or pattern assertion

## Gap ID
ID: `gap:rust:src/lib.rs:discounted_total:predicate_boundary:predicate:subtotal==discount_threshold`

## Missing check details
- kind: `static_discriminator_gap`
- probe family: `predicate`
- changed expression: `subtotal >= DISCOUNT_THRESHOLD`
- before: `subtotal > DISCOUNT_THRESHOLD`
- after: `subtotal >= DISCOUNT_THRESHOLD`
- expected sink: `return_value`
- missing value or check: `subtotal == DISCOUNT_THRESHOLD` — No related test call uses subtotal equal to DISCOUNT_THRESHOLD; observed subtotal values: 10_001, 9_999; target DISCOUNT_THRESHOLD value: 10_000
- fix site: `tests/pricing.rs:9` `above_threshold_is_discounted`
- current oracle: `assert_eq!(discounted_total(10_001), 9_501);` (exact_value/strong)
- explain: `ripr explain --root <root> --worktree probe:src_lib.rs:predicate:76d6a745`
- confidence: 0.92 (static_only)
- limitation: `oracle_source_location_unavailable` — The producer did not provide an exact assertion source location.
- limitation: `suggested_assertion_unavailable` — No producer-owned symbol-resolved assertion template is available.

**Fix instruction:** test location found — open the related test and check what it asserts

## Related Tests
- `tests/pricing.rs:9` `above_threshold_is_discounted` — strong exact value oracle: `assert_eq!(discounted_total(10_001), 9_501)`; misses: no test input reaches `subtotal == DISCOUNT_THRESHOLD`
- `tests/pricing.rs:4` `below_threshold_is_unchanged` — strong exact value oracle: `assert_eq!(discounted_total(9_999), 9_999)`; misses: no test input reaches `subtotal == DISCOUNT_THRESHOLD`

## Weakness
- Missing check value: subtotal == DISCOUNT_THRESHOLD

---
Analysis snapshot: generated 20 seconds ago; last refresh took 79 ms.
```

Fallback behavior preserves three levels:

1. **Snapshot + matching finding** — evidence-rich hover with RIPR stage
   summaries, the gap ID and missing-check details when a gap record matches,
   related tests, weakness notes, and snapshot age.
2. **Diagnostic without matching finding** — diagnostic-only hover showing the
   classification, message, and finding or probe identifiers.
3. **No diagnostic at position** — generic guidance hover.

Seam hovers use the same snapshot footer when a matching seam diagnostic is
available. They open with `changed behavior` and `How well tests check this`, and also include a `Why this diagnostic?` section that makes the
static classification legible:

```text
## Why this diagnostic?
the tests found check this loosely, or a specific value or check is missing.

Strong evidence:
- reach yes: Related tests appear to reach `src/lib.rs::discounted_total`: above_threshold_is_discounted, below_threshold_is_unchanged
- observation yes: Observation evidence is `yes`

Weak / missing evidence:
- missing value or check `DISCOUNT_THRESHOLD (equality boundary)`: observed values do not include the equality-boundary case for this predicate (DISCOUNT_THRESHOLD = 10_000)

Recommended next move: Add an exact-value assertion for the equality boundary.

## Suggested test shape
- file: `tests/pricing.rs`
- name: `discounted_total_boundary_test`
- candidate value: `DISCOUNT_THRESHOLD (equality boundary)`
- assertion shape: assert_eq!(discounted_total(/* boundary input where subtotal >= DISCOUNT_THRESHOLD */), /* expected */)
  (replace each /* ... */ comment with a real value from your test before using it; the expected value is what the change is meant to produce; if the code produces something else, report it instead of asserting it)

## First useful action
- status: `actionable`
- action: `write_focused_test`
- title: Add equality-boundary discriminator test
- target: `tests/pricing.rs`
- verify: `ripr agent verify --root <root> --json`
- receipt: `ripr agent receipt --root <root> --json`

## Handoff, verify, and receipt commands
- packet: `ripr agent packet --root <root> --seam-id <seam-id> --json --out target/ripr/agent/agent-packet.json`
- brief: `ripr agent brief --root <root> --seam-id <seam-id> --json --out target/ripr/agent/agent-brief.json`
- before snapshot (run before adding the test): `ripr pilot --root <root> --mode <mode>`
- after snapshot: `ripr check --root <root> --mode <mode> --format repo-exposure-json > <root>/target/ripr/pilot/after.repo-exposure.json`
- verify: `ripr agent verify --root <root> --before target/ripr/pilot/repo-exposure.json --after target/ripr/pilot/after.repo-exposure.json --json --out target/ripr/agent/agent-verify.json`
- receipt: `ripr agent receipt --root <root> --verify-json target/ripr/agent/agent-verify.json --seam-id <seam-id> --json --out target/ripr/agent/agent-receipt.json`

## Limits
- Static evidence only; this hover does not run mutation testing or prove runtime adequacy.
- Suggested assertions are work-order guidance, not generated tests or source edits.

## Next step
Add an exact-value assertion for the equality boundary.
```

The block above is abridged: the hover also has `changed behavior`, `How well
tests check this`, `Evidence`, `Observed values`, `Missing value or check`,
`Related tests` and `Repair card` sections, and some evidence lines. The command
list starts with a `repair (start here)` line that runs `ripr agent repair ...
--phase before`; while source files are uncommitted, it is replaced by the
commit command to run first.

The first-useful-action block appears only when
`target/ripr/reports/first-useful-action.json` exists, matches the current
workspace root, and selects the same seam ID as the hover diagnostic.

This keeps saved-workspace staleness visible without claiming that unsaved
document text has been analyzed.

## VS Code Extension Tests

Smoke tests run inside a real VS Code instance via `@vscode/test-electron`,
under the source-build toolchain above:

```bash
cd editors/vscode
npm ci
npm run test:e2e
```

The suite activates the extension in a fixture Rust workspace and verifies
command registration, defaults-first `draft` mode, LSP-first seam context
collection with CLI fallback, targeted-test brief copying, suggested assertion
copying, related-test opening, malformed command argument handling, and
`restartServer` callability. When a test server path is supplied, the suite also
opens the boundary-gap and editor gap cockpit fixtures through the real server
path, waits for diagnostics, checks hover evidence and static-limit ordering,
checks bounded actions, copies packet, verify, and receipt payloads, and opens
the best related test only when the path is safe. Agent-loop command copy
handlers fail closed unless the payload matches the expected label, root, base,
mode, identity, and target artifact contract. CI runs the suite headless with
`xvfb-run`.

## Current Limitations

The preview extension does not yet provide:

- bundled native server binaries
- platform-specific VSIX packages
- automatic Rust or Cargo installation
- deep editor UI beyond diagnostics, evidence hovers, code actions, and basic
  commands
- unsaved-buffer analysis overlays
