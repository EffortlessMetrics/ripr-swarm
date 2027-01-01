# MCP workspace session server

`ripr mcp` serves RIPR's bounded, read-only workspace session over the
[Model Context Protocol](https://modelcontextprotocol.io/): newline-delimited
JSON-RPC on stdin and stdout. It tells an MCP client which repository root
RIPR would use, what RIPR is and is not allowed to do there, and — after an
explicit `ripr_refresh` — the completed session snapshot: a deterministically
bounded working set of canonical items and one complete evidence document per
item. It never edits source, runs tests or mutation, or executes verification
commands; `ripr_prepare_repair` only creates an in-memory transaction that
authorizes nothing (see [What it does not do](#what-it-does-not-do)).

The design boundary is [ADR 0022](../adr/0022-mcp-is-a-bounded-projection.md).

## Launch

```bash
ripr mcp --stdio [--root PATH]
```

`--stdio` is the default and only transport. With `--root`, RIPR uses that
exact directory. Without it, RIPR starts at the current directory and walks up
to the nearest directory containing `.git`, falling back to the nearest one
with a project file such as `Cargo.toml`, `package.json`, or `pyproject.toml`.
A directory containing only `.git` (a directory, or a gitfile as in worktrees
and submodules) is a valid repository root: `.git` itself counts as the
repository marker (#3927). Clients often start servers outside the repository,
so pass an absolute `--root` when yours does.

A generic MCP client entry:

```json
{
  "mcpServers": {
    "ripr": {
      "command": "ripr",
      "args": ["mcp", "--stdio", "--root", "/path/to/repo"]
    }
  }
}
```

### Register with a coding agent

`ripr` must be on `PATH` (or use its absolute path as `command`). Agents start
stdio servers from the project directory, so omitting `--root` resolves the
repository the agent is working in; pass an absolute `--root` if your client
starts servers elsewhere.

```bash
# Claude Code: writes a shareable .mcp.json in the project
claude mcp add --scope project ripr -- ripr mcp --stdio
# or let ripr write it (keeps your other servers): ripr init --mcp

# Codex: writes a shareable .codex/config.toml (keeps your other settings);
# Codex loads it once you trust the project
ripr init --agents codex --mcp
# or add it to your user config for every project
codex mcp add ripr -- ripr mcp --stdio

# Cursor: writes .cursor/mcp.json (same mcpServers shape), keeping your other servers;
# it also writes ripr.toml, .mcp.json and the .cursor/rules/ripr.mdc rule file
ripr init --agents cursor --mcp
```

Cursor reads the same `mcpServers` entry from `.cursor/mcp.json`; see the
[agent quickstart](../AGENT_QUICKSTART.md) for the matching Cursor rule file.

Equivalent Codex `config.toml` entry (project `.codex/config.toml` or user
`~/.codex/config.toml`):

```toml
[mcp_servers.ripr]
command = "ripr"
args = ["mcp", "--stdio"]
env = { RIPR_MCP_TOOLS_LIST = "slim" }
```

A registered server still needs the client's own approval step before its
tools reach a session. These snippets use each client's documented MCP
registration; the repository has not yet retained cold-session proof that
either client completes the flow (tracked in #3092), so treat them as
configuration, not a support claim.

For Muse, use the [native RIPR package](../../plugins/muse/ripr/README.md).
It declares the `core` MCP server and the `ripr-setup` and `ripr-repair`
skills; its guide covers installation, explicit approval, updates, and
starting a fresh session in the target repository.

Every `ripr_refresh` result carries a top-level `fresh_for_working_tree`
(`true` for a saved-worktree snapshot or a committed one with no uncommitted
edits outside the analysis; `false` after a failed attempt, with edits the
analysis cannot see, or when saved source moved while the refresh ran; `null`
with no snapshot) and a `verify` block naming
`ripr_refresh {"source": "worktree"}` as the re-check after editing tests,
except a failed refresh with no snapshot, which analyzed nothing and so
omits `verify`; its failure `recovery` is the next step (#17486). ripr
runs no tests; run them yourself. A refresh whose attempt failed returns
`isError: true`; the document keeps the typed `attempt.failure` and the
`last_known_good` snapshot. After a failed attempt the retained `snapshot`
and `scope` (and the status session's `last_completed_snapshot` and `scope`)
additionally carry `stale: true`, `freshness_state:
"stale_after_failed_attempt"`, `retained_from: "last_good"` and
`failed_request_base` (the base the failed request named, or `"default"`), so
they are not read as the answer to the failed request (#17007). The gap
list, gap, top limitation, snapshot resource, repair card and prepare repair
documents served from that retained snapshot carry the same four fields at
their document root (#18296). A successful refresh clears the marker.
A successful refresh that replaces an earlier
snapshot in the same session also carries `since_previous` (#18063): the
previous snapshot id, base and source, whether the two analyzed the same base
(`comparable`; a committed refresh followed by a worktree one over the same
base is the ordinary re-check), whether the new snapshot is `identical`, the canonical
ids `added` and `removed`, each `class_changed` (`before`/`after`), each
`related_tests_changed` count, how many items kept their class (`unchanged`,
which still counts an item whose related-test count changed), those
unchanged-class items that still carry a `static_limitation`, and a `note`.
`comparable` compares the requested base as spelled, so a default base and
the same branch named explicitly read as not comparable. Each list holds at
most 20 entries beside its exact `*_total`. It is the re-check signal after a
test edit: an unchanged class with a static limitation is expected while that
limitation holds, and an identical snapshot means no evidence changed. It
compares static readings only and says nothing about whether a test fails.
Items that share a canonical id are compared one by one (see [Shared
canonical ids](#shared-canonical-ids)). Only source order tells them apart: an
unchanged count pairs them in that order, so two that swap classes are two
`class_changed` entries. A changed count pairs them only when the members of
the larger side hold the same class, related-test count and limitation
(removing one of two alike items lists the id in `removed` once); otherwise
which one remains is not known, and every earlier one is listed in `removed`
and every current one in `added`. An `added` member of a shared id is its
`finding_id`, and `class_changed`, `related_tests_changed` and
`unchanged_with_static_limitation` entries for a shared id also carry the
member's `finding_id`.
The first refresh of a session and a failed refresh omit it. `ripr_get_gap` bounds
`discriminator_availability.observed_values` to 12 entries (those at or just
after a related test's line first) and reports `observed_values_total` and
`observed_values_omitted`. A cut item also names the digest of its complete
record; see [Reading a cut record](#reading-a-cut-gap-record).

An agent edits the worktree, so `ripr_refresh` with no `source` makes the
same choice as `ripr check` (#13096): it analyzes saved staged and unstaged
tracked edits when any exist, and the committed default-branch diff when the
tree is clean or has only untracked files. Every refresh result reports
`requested_source` (`"default"` when omitted) beside `captured_source`, so the
choice is visible for a clean tree too (`captured_source` is `null` until a
snapshot exists). `{"source": "worktree"}` or `{"source": "committed"}` forces one
input. A worktree snapshot is tagged `source: "worktree"` and discloses that
unsaved editor buffers are outside. The findings producer and the seam
inventory each record the raw Rust bytes they read; when they agree
(`scope.consumed_source_commitment: "established"`, `repair_cards:
"available"`) the same repair readiness, `ripr_get_repair_card` and
`ripr_prepare_repair` the committed refresh offers are available, behind their
usual per-item gates, and the producer commitment is part of the snapshot
identity. When a saved file or `HEAD` moved between the two producers, or any
input was not observed (`not_established`, `withheld`), every item is
`repair_packet_ready: false` with `worktree_source_not_committed` naming the
cause. When the cause is a saved file or `HEAD` that moved while the refresh
ran, the snapshot describes no single saved state: `fresh_for_working_tree` is
`false`, and `ripr_get_repair_card` and `ripr_prepare_repair` refuse with
`stale_snapshot` and a `ripr_refresh` recovery (#17764); refresh again once
the edit settles. Any other unobserved input refuses the card with
`incomplete_inventory`. Untracked files stay excluded
until `git add -N <paths>`. The server does not watch the worktree, so
refresh again after edits.

Initialize instructions, the refresh tool and source-schema descriptions, and
`ripr mcp --help` name this conditional custody route before analysis. Saved
tracked input alone never promises a repair-ready item. Established producer
custody is necessary for a worktree card, alongside the ordinary card-admission
checks. An admitted card may still be not ready: readiness depends on the
per-item gates, and a not-ready card retains finding guidance. The retained
`witness_bound_card_projects_the_shared_handoff_card` test exercises that
distinction. The real stdio regression
`refresh_source_worktree_serves_repair_card_and_readiness_with_established_custody`
exercises successful saved-test edits; the custody controls for source, test
oracle and HEAD movement retain the refusal boundary (#13194).

Requested and captured source are separate facts:
a failed worktree request keeps the last committed snapshot tagged
committed, and the reverse. A commit on the default branch itself leaves an
empty committed diff; `ripr check --worktree --format json` remains the
outside-MCP route.

When the repository's default branch is not `main` or `master` (for example
`trunk`) and there is no `origin/main`, the default base cannot be resolved and
`ripr_refresh` fails with `analysis_failed` naming candidate branches. Retry
`ripr_refresh` with its optional `base` argument (`{"base": "trunk"}`, plus
`"source": "committed"` to keep committed input on a dirty tree): it is
the only way to choose a base from inside MCP, since `ripr mcp` has no `--base`
flag. Each refresh states its own base, so omitting `base` returns to the
default branch. The additions are explicit-base-only so a base-less caller
sees the unchanged v1 shapes: `ripr_refresh` adds `requested_base` and
`ripr_workspace_status` reports `session.current_desired_input.base:
explicit` with `base_revision` only after a refresh named a base, and the
committed snapshot's `session.analysis_outcome.identity.base_revision` names
the base it analyzed. When the worktree is clean, `ripr_refresh` `scope` adds
`analyzed_base` for the same fact so clients need not infer it elsewhere
(#9190). A
directory with a project marker but no usable Git work tree is a validated
root, but refresh needs Git; status then adds `workspace.root.git_work_tree`
(`not_detected`, or `marker_invalid` when the nearest `.git` is neither a
directory nor a gitfile whose first line is `gitdir: <path>`) with a
limitation instead of leaving that to the first failed refresh. The field is a
bounded marker probe, not a Git invocation, and is absent when a plausible
marker exists: absence does not mean Git accepted it.

When a worktree refresh found changed files but no behavior candidate
(`no_behavioral_candidates` with zero items; most often only tests were edited
after the production change was committed onto the base), `ripr_refresh` adds a
`worktree_base_hint` (`why`, `pass_base`, #13096). `pass_base` names the retry:
`base` set to a commit before the production change with the worktree source
kept, for example `{"source": "worktree", "base": "HEAD~1"}`. The server names
it and never infers or widens the base.
`ripr check` prints the matching hint for the same state.

When a committed refresh analyzed nothing (`no_scope`, `no_changed_lines` or
`no_behavioral_candidates` with zero items), `ripr_refresh` adds an
`empty_scope_hint` (`why`, `pass_base`, `pass_source`, #11213; a deletion-only
diff omits `pass_base`, see below): the default base
may have resolved to the analyzed commit (detached HEAD, `origin/HEAD` at HEAD),
and `base` or `source: "worktree"` widen the diff. The hint never changes the
outcome kind and an empty result is not an all-clear. For a base-less
`no_scope` or `no_changed_lines` snapshot the hint also carries
`pass_base_last_commit`, which names `{"source": "committed", "base": "HEAD~1"}` as the retry when the
change under review is the last commit (#13096); the server names it but never
infers it.
When that committed diff only deleted files (`no_scope`, at least one deleted
file and no other file section, not even an added empty file), a base retry cannot help, so the hint
carries `why` (the diff only deleted files, naming them with the same wording
as the `ripr check` stderr note), `deleted_file_count` and `pass_source`, and
omits `pass_base` and `pass_base_last_commit` (#16977).

`ripr_refresh` is read-only with respect to source, but the shared analysis
writes its warm cache under the root's `target/ripr/`. Cargo projects normally
gitignore `target/`; in a repository that does not, those files show as
untracked in `git status` and are never source.

## Progressive flow

```text
ripr_workspace_status   → root, authority, session facts (no evidence)
ripr_refresh            → one bounded static analysis, commits the snapshot
ripr_list_gaps          → deterministic bounded working set (summaries only)
ripr_get_gap            → one item's complete bounded evidence
ripr_get_top_limitation → the earliest producer limitation for one item
ripr_prepare_repair     → readiness-gated in-memory repair transaction
ripr_get_repair_attempt → one session or durable attempt, read-only
ripr_get_receipt_status → one attempt's receipt state, read-only
ripr_get_repair_card    → one item's bounded repair card, read-only
ripr_list_repair_attempts → durable attempt discovery, before or after refresh
```

Read one document per listed item (#21275): `ripr_get_repair_card` when the list
says `repair_packet_ready: true`, otherwise `ripr_get_gap`. A card or a repair
start for any other item is refused. When no item is ready, work by hand: where
no existing test would fail if the line were wrong, add one exact test, run it,
see it fail with the line broken, and stop.

Status and list calls never return the full evidence graph; read one item at
a time through the tool or the resource.

### Re-read policy (no conditional reads over stdio)

`resources/read` has no conditional form: stdio has no HTTP 304, the server
answers every read with the full document and sets `ttl_ms: 0`. The supported
way to avoid paying for an unchanged document is the snapshot identity, which
is already content-addressed (`snapshot:sha256:` over the typed outcome, the
canonical item identities and each item's evidence digest) and is carried by
every status, list, gap, limitation and card document:

- A `ripr://gap/{canonical_id}` or `ripr://snapshot/{snapshot_id}` document
  read under snapshot `S` stays valid while `S` is the current snapshot. Do
  not poll it. The one field that can change under an unchanged `S` is
  `item.links.repair_attempt`, which binds when `ripr_prepare_repair` creates
  a session transaction; read the attempt through its own tool.
- To learn whether the snapshot moved, call `ripr_refresh` (the only call that
  commits one) or compare the `snapshot_id` already on the last small
  response you hold. A new `snapshot_id` is the signal to re-read; an equal
  one means every item document under it is unchanged.
- `ripr_workspace_status` carries session facts that are not content-addressed, so
  it is the poll target of last resort; prefer `ripr_list_gaps` with `limit: 1` when
  only the snapshot identity is wanted.

A request-side conditional read (a client-supplied seen digest answered with a
minimal "unchanged" document) and a narrower status payload remain open design
choices tracked on #13328; neither is implied by this policy.

## Shared canonical ids

Two findings can have one `canonical_id`, for example the same changed text
twice in one function. `canonical_id` means the same here as in `ripr check`
and in receipts, so it names both. Only for such a group:

- every list and snapshot row also carries `finding_id` and
  `canonical_gap_group_size` (the check JSON field), and the list adds one
  `limitations` line saying so;
- `finding_id` is the row's address: `ripr_get_gap`, `ripr_get_top_limitation`,
  `ripr_get_repair_card`, `ripr_prepare_repair` and their resources accept it
  and serve that item, and the links and next actions of that item use it;
- a `ripr_get_gap` (or `ripr://gap/{canonical_id}`) read by the shared id
  serves the first item and adds `shared_id`: `canonical_id`,
  `canonical_gap_group_size`, `served_finding_id`, `members` (`finding_id` and
  `line`, at most 20) and `next`;
- every other single-item tool (`ripr_get_top_limitation`,
  `ripr_get_repair_card`, `ripr_prepare_repair`) and its resource refuses the
  shared id with `invalid_argument` instead of picking a member:
  `data.argument` is `canonical_id`, `data.allowed` lists the member finding
  ids (at most 20), and the detail names each with its line;
- a member the list reports not repair-ready is never served a ready repair
  card: an item the shared gate resolves to several seams (`seam_ambiguous`,
  for example the same guard written twice) gets the card's `seam_not_found`
  refusal, whether or not its id is shared.

The `brief` text mode prints `finding_id=` on those list rows and a
`shared canonical_id` line on that gap read.

A finding id is valid for the snapshot that listed it: a source edit can
renumber its `.2` suffix, so read the list again after a refresh.

## Top limitation

`ripr_get_top_limitation` (and the equivalent resource
`ripr://gap/{canonical_id}/limitation`) returns the earliest producer fact that
prevents a safe repair route for one canonical item of the current completed
snapshot, as a `ripr-mcp-gap-limitation-v1` document. The `limitation` block
carries `kind`, `stage`, `reason`, `recovery`, `retryable`, `prohibited_claim`
and a `restart` identity (`snapshot_id`, `canonical_id`, `route`). It re-uses
the existing vocabulary and never invents a limitation:

| `stage` | `kind` | Source |
| --- | --- | --- |
| `producer_static_limit` | the finding's `static_limit_kind` token | `describe()` / `next_step()` of the shared static-limit vocabulary |
| `seam_admission` | a shared seam-validator code (for example `seam_already_gripped`) | the validator behind `ripr repair` |
| `repair_readiness` | the first failing readiness gate (for example `fix_site_not_established`) | the commit-time readiness block of `ripr_get_gap` |
| `none` | `no_limitation_established` | no limiting producer fact; not a runtime or sufficiency result |

Order is upstream first: a producer static limit outranks every readiness
gate, and the seam validator outranks the finding-level gates, so a
renderer-convenient limitation never replaces the fact that owns the stop. An
item with no limitation answers with the explicit `no_limitation_established`
kind, never `null`. A source-custody withhold is `retryable` without a test
change. Its recovery retains the custody owner's source-specific remedy:
a committed refresh over dirty Rust files recommends committing them or using
`source: "worktree"`; a saved-worktree disagreement recommends refreshing
once edits settle. Keep the snapshot's explicit `base`, if any, in the refresh
request and re-read the limitation against the new snapshot. The read uses
committed facts, so repeated reads are identical
and analysis is never rerun. Failures are the gap read's: `stale_snapshot`,
`item_not_found`, `no_snapshot`, `workspace_unavailable`, `result_too_large`,
plus `invalid_argument` for a [shared canonical id](#shared-canonical-ids).
The resource route reads the whole canonical id before the `/limitation`
suffix; an existing item whose id itself ends in `/limitation` keeps the plain
gap route.

## Durable attempt discovery

`ripr_list_repair_attempts` reads the default durable CLI attempt store through
its canonical inventory/validation authority; it works before `ripr_refresh`.
It never creates a missing store. MCP in-memory transactions are excluded:
their IDs come from `ripr_prepare_repair`.
The shared inventory includes manifest-bearing directories; an unpublished
reservation without `attempt.json` is excluded. A manifest-bearing directory
whose name cannot be represented as UTF-8 refuses the entire inventory with
`attempt_invalid`, preserving identity rather than returning lossy or partial rows.

The structured `ripr-mcp-repair-attempt-list-v1` document returns `inventory_id`,
root identity, observed repository HEAD, `total`, `valid`, `invalid`, `omitted`,
`items`, `page`, and continuation routes. Valid rows carry `attempt_id`, state,
seam, repository HEAD, shared live currentness and receipt status, and links to
the existing detail reads. Invalid rows carry only directory identity and a
bounded `attempt_invalid` refusal; unvalidated manifest fields are never facts.
`omitted` counts all rows outside this page, including earlier pages.

Rows sort by identity/directory name, never modification time. `offset` defaults
to zero; optional positive `limit` is capped at 256 rows and the full structured
MCP envelope byte budget. Follow `continuation.next_page.arguments`, which pins
`inventory_id` and advances by the number actually returned. The identity binds
root, observed HEAD and all summary rows. Changed observations return typed
`stale_inventory` with `current_inventory_id`; restart at offset zero without
the old identity. A missing store is an empty inventory, an unavailable root (never
started, or deleted after start) is `workspace_unavailable` with restart recovery, and a store-level read refusal is `attempt_invalid`.

This is a live observation, not an atomic filesystem snapshot. Output is bounded;
canonical validation still reads the whole store. Receipt status retains the
same currentness and completeness rules as `ripr_get_receipt_status`. Discovery
runs no tests or verification and grants no execution or edit authority.

## What it exposes

| Surface | Name |
| --- | --- |
| Tool (no arguments) | `ripr_workspace_status` |
| Tool (`base?`, `source?`) | `ripr_refresh` |
| Tool (`snapshot_id?`, `offset?`, `omitted_offset?`, `independent_pages?`, `limit?`, `file?`, `class?`, `language?`, `repair_ready?`) | `ripr_list_gaps` |
| Tool (`canonical_id`, `snapshot_id?`, `cursor?`) | `ripr_get_gap` |
| Tool (`canonical_id`, `snapshot_id?`) | `ripr_get_top_limitation` |
| Tool (`canonical_id`, `snapshot_id?`) | `ripr_prepare_repair` |
| Tool (`attempt_id`) | `ripr_get_repair_attempt` |
| Tool (`receipt_id`) | `ripr_get_receipt_status` |
| Tool (`canonical_id`, `snapshot_id?`) | `ripr_get_repair_card` |
| Tool (`inventory_id?`, `offset?`, `limit?`) | `ripr_list_repair_attempts` |
| Resource (`application/json`) | `ripr://workspace/status` |
| Resource template | `ripr://snapshot/{snapshot_id}` |
| Resource template | `ripr://gap/{canonical_id}` |
| Resource template | `ripr://gap/{canonical_id}/limitation` |
| Resource template | `ripr://repair-attempt/{attempt_id}` |
| Resource template | `ripr://receipt/{receipt_id}` |
| Resource template | `ripr://repair-card/{canonical_id}` |

The snapshot template accepts both the raw canonical id
(`snapshot:sha256:<digest>`) and its URI-template expansion
(`snapshot%3Asha256%3A<digest>`). Hex escapes may use either case. Only the
captured id is decoded, once; the response echoes the original request URI.
With a completed snapshot, double encoding, malformed escapes, non-UTF-8
bytes and stale ids retain a typed `stale_snapshot` refusal with the current
canonical identity and recovery. The namespace remains exact, and one literal
trailing slash is tolerated. Pass raw canonical ids in JSON tool `snapshot_id`
arguments; URI decoding applies only to resource reads (#13229).

`ripr_workspace_status` and `ripr://workspace/status` return the same JSON
document, schema `ripr-mcp-workspace-status-v1`. It wraps:

- the `ripr-workspace-status-v1` workspace block (the root is resolved once at
  startup, never re-resolved; the configuration posture follows the last
  completed refresh): root validation state, discovery source, repository
  markers, a root `error_code` when unavailable, and a hashed host-local
  `identity` — the absolute path is never returned; the configuration
  posture (`loaded` with its `project_config_identity` when the root's
  `ripr.toml` resolves, `detected_not_loaded` when one is present but
  cannot be read or parsed, `built_in_defaults_only` when none does);
  `trust` and `authority` facts with
  source edit, verification execution, mutation execution, and model provider
  all `none`;
- a `ripr-mcp-session-v1` session block: the current desired input (workspace
  diff against the resolved default branch or the explicit `ripr_refresh`
  `base` with `base_revision` when present, the analysis mode from `ripr.toml`
  `[analysis] mode` (`draft` when unset), the workspace's own
  configuration), the current
  attempt state (`no_snapshot`, `in_flight`, `completed`, `failed`), the last
  completed snapshot identity, last-known-good state, freshness relative to
  the last completed refresh (`current_at_last_refresh`, or
  `stale_after_failed_attempt` once a later attempt fails),
  the committed snapshot's typed `AnalysisOutcome`, an additive
  `language_completeness` list of `{language, status}` rows from the same
  analysis run (present only once a snapshot is committed, on the status tool
  and the status resource; supported readers use the advertised `outputSchema`
  or tolerate unknown keys), and
  profile and support facts. Complete-zero and incomplete-zero outcomes stay distinct
  through the typed outcome; a partial outcome keeps its typed limitations;
- the transport, tool, resource, resource-template, and byte bounds under
  `mcp`.

`ripr_refresh` analyzes the default-branch diff through the shared check
authority, then commits the completed snapshot into the session. Like
`ripr check`, an omitted `source` reads saved staged and unstaged tracked
edits when any exist and committed input otherwise; untracked files are
outside either way. The initialize/discover instructions, refresh tool
description, and MCP help disclose this before invocation. One case is named
apart: a working-tree refresh reads test files from disk, so a test in an
untracked file can close a gap. `scope.untracked_edits.remedy` on the refresh
and a `limitations` line on `ripr_list_gaps` then name the file, say its tests
may count although Git does not hold them, and say to `git add` it before
committing, because a committed refresh will not see it. When a finding
matched more related tests than it keeps, the answers say that a test in an
untracked file may count, and name the files. A committed refresh never
carries these sentences.
`ripr check --committed` and `source: "committed"` select committed input;
`ripr check --worktree --format json` and `source: "worktree"` select staged
and unstaged tracked edits (RIPR-SPEC-0211, #7357, #13096: repair cards and readiness only with an
established producer-custody agreement, withheld with the cause
otherwise). `ripr_get_repair_card` re-verifies, on every read, the captured
digests of the files the card's evidence is bound to: an edit or commit after
`ripr_refresh` (the server does not watch the worktree) refuses with
`stale_snapshot`, names the path and says to run `ripr_refresh` again.
`ripr_prepare_repair` runs the same shared check before it creates or replays
a transaction, ahead of the ineligible (negative) documents, and refuses with
the same typed `stale_snapshot` (#15240) when a checked file changed or was
deleted. `ripr_get_gap`, `ripr_get_top_limitation` and their
`ripr://gap/{canonical_id}` resources run the same check over the same files
and refuse the same way (#17439), so evidence for a test the agent already
edited is never served as current; `ripr_list_gaps` and status do not re-read
files. The check is point-in-time: the server does not lock workspace
files, so an edit that lands after the check is caught by a later call. The checked files are those with a captured digest among the bound
seam's evidence files plus, for every item, its own file, its fix-site file
and its related test files (#21582). A Rust item keeps at most 8 related
tests, so a file that only a dropped one lives in is compared for a Rust item
bound to a seam and not for one bound to none; Python, TypeScript and
JavaScript items compare every related test file.
Seam evidence paths are compared in their native spelling; rendered item and
fix-site paths drop a leading `./` and decode stable path text, so on Unix a
literal backslash stays a file-name byte (`src/a\b.rs` is not `src/a/b.rs`)
and only on Windows is it a separator.

Python, TypeScript and JavaScript items run the same check on the gap,
limitation and prepare reads (#20432). The checked files are the item's own
file, its fix-site file and its related test files, compared as raw bytes with
what the language adapter read during the refresh, whether or not the workspace
holds any Rust source. Other inputs to the analysis (for example
`conftest.py`, helper modules, `package.json` or a runner config) are not
re-read, and neither is a change that only moves `HEAD` without changing a
checked file: run `ripr_refresh` after such a change.

An item with a file that no read compares is served, and its gap document says
`source_currentness: "not_checked"`, never `candidate_current`.
The files looked at are the item's own file, the existing file its fix site
names and its related test files (for a Rust item, those of the at most 8
related tests it keeps). A Rust item compares them whether or not it is bound
to a seam (#21582). A file has nothing to
compare with when a committed refresh found it different on disk from the
`HEAD` content it analyzed (or it changed during that refresh), and for a Rust
item when the snapshot bound no Rust custody (for example a committed refresh
with any uncommitted or untracked Rust source or test file, related to the item
or not; no file of a Rust item is compared then). For a Python, TypeScript or
JavaScript item the other files are still compared and can still refuse.
`not_checked` is an MCP read-time value: it only ever replaces
`candidate_current`, so a gap document carries `candidate_current`,
`not_checked`, `base_deleted`, `moved_or_renamed` or `unresolved_subject`.
`ripr_get_top_limitation` and `ripr_prepare_repair` name the first such file in
`limitations`: commit your edits and run `ripr_refresh`,
or refresh with `source: "worktree"`, to compare it.

A ready Rust item whose own file, or an
existing test its fix site names, has no captured digest (an absolute or
`..` path, or an unavailable capture) is refused with `stale_snapshot`,
`data.custody: "not_verifiable"` and a recovery that does not promise
`ripr_refresh` will clear it. A proposed new test file with no captured digest
is not custody-checked; a ready packet says so in `limitations`. A committed refresh whose findings and checkout Rust files were not
shown to agree (a consumed file edited, staged, deleted or changed during the
refresh, or any uncommitted or untracked Rust source or test file, including
one outside the diff) likewise withholds repair cards (`incomplete_inventory`)
and turns repair-ready items not ready (`worktree_source_not_committed`; an
item already not ready keeps its own reason) and says why, because its
findings read committed content while the cards would read the checkout;
commit the uncommitted Rust source or test files (untracked ones included) and
refresh again. A gitignored non-generated Rust file (including a vendored Rust
tree) also withholds, because the findings producer has no captured observation
of it; commit it with `git add -f` or remove it. A dirty non-Rust file, or a
gitignored non-Rust file, does not withhold. The
existing response `scope` note discloses detected excluded edits. The call blocks until the attempt reaches a terminal state and reports it: `completed` with the new
snapshot identity (a `snapshot:sha256:` digest over the typed outcome, the
canonical item identities, and each item's evidence digest — equivalent
roots at equivalent inputs share one portable identity, while the concrete
root evidence stays a separate
host-local hash), `failed` with a typed failure code and bounded detail (the
last-known-good snapshot is kept), `in_flight`, or `workspace_unavailable`.
A failed attempt's `recovery` follows the cause: for a failure the analysis reports, a deleted root says do not retry and restart the server with
a valid `--root`, a failure naming a missing merge base on a shallow clone says fetch history before retrying, an oversized diff scope says do not retry the same call and pick a nearer base after the current merge base (the comparison already starts at the merge base) or raise the limit, and only a failure with no
such cause says to retry `ripr_refresh`. A branch with no commit yet says so and names the route that works, whether or not the default base resolves: `git add` the files and call `ripr_refresh` with `{"base":"HEAD","source":"worktree"}`. A root that vanishes while the refresh runs answers the same restart route from whichever stage meets it (#20434), and a refresh whose remaining steps finish after the root was deleted fails with that route instead of reporting `completed` (#21582); a root that held a `.git` entry when the refresh started and has none when it ends counts as deleted, since a late cache write can recreate the empty directory. Unresolved conflict markers (`unsupported_profile`) carry the analysis's own `resolve_conflicts` instruction. Where the index holds unmerged entries, a saved-worktree attempt says to resolve and `git add` them, and names the `source: committed` read only when that read's own diff holds no conflict region; with no unmerged entry it names a `git grep` that finds the marker lines, and says to commit their removal when they remain only in removed lines, or to pass a `base` at or after the commit that already removed them. A root that is absent or no longer a directory gets the restart route; a permission or other I/O failure keeps the retry and its cause. A configuration refusal raised before the analysis starts (`ripr.toml`, `RIPR_GIT_TIMEOUT`) keeps its own recovery.
An attempt runs to a terminal state and never manufactures a snapshot. A
`notifications/cancelled` for the running refresh, or end of input during it,
aborts the analysis through the same bounded cancellation a termination signal
uses: on Unix owned Git process groups are terminated (a non-Unix attempt stops at its next checkpoint and does not own process groups), the attempt settles as `failed`
(`analysis cancelled`) and commits nothing, and the last-known-good snapshot
is kept. A superseded attempt is never committed either.
A refresh costs what `ripr check` costs on the same input, which on a large
repository can be minutes (#15983). While a refresh runs the stdio transport
keeps reading input and answers, one at a time, the requests whose answer
does not depend on that attempt: `ripr_workspace_status` (and
`ripr://workspace/status`), which reports `attempt_state: "in_flight"`,
`ping`, and the `tools/list`, `resources/list` and `resources/templates/list`
catalog. A refresh that omits `source` is already in flight while Git checks
for saved tracked edits. A `ripr_refresh` written while another runs is refused with
`analysis_in_flight` and starts no second analysis, even when the first
attempt ends before the repeat is dispatched. Every other request (a snapshot
or repair read) is held until the refresh reply is flushed, so a request
written straight after `ripr_refresh` reads the state that refresh leaves: its
snapshot on success. Input is still read behind one held request: a status
call, `ping` or a `notifications/cancelled` written after it is answered (or
applied) beside the refresh, a repeated refresh is refused in flight while the
attempt runs (and held in order once it has ended), and a cancelled held read
gets no reply (#17790). A second held request stops reading until the refresh
ends, so poll status rather than queueing evidence reads. A request that reuses
the id of one still unanswered is refused with `-32600` under a null id,
naming the duplicate, and is not run; the first request keeps its id and its
reply (#20442). An answered request's id is free again. A client-side timeout stops nothing: the attempt
still runs to its end. Do not re-send `ripr_refresh` while it runs; poll
`ripr_workspace_status` until `attempt_state` leaves `in_flight`. It then
reports that attempt's outcome: the committed snapshot, or the typed failure
(with its own recovery, which may be to refresh again) and the earlier
snapshot kept. A typed `notifications/cancelled` for the running refresh is
read and aborts the analysis: the SDK sends no reply for the cancelled
request, the admission slot is released, and the attempt settles as a failed
(cancelled) attempt promptly, bounded like a termination signal rather than by
the analysis size. A following `ripr_workspace_status` reports that failure
and the kept last-known-good snapshot; a snapshot or repair read sent before
the attempt has settled is answered `analysis_in_flight`, and so is a new
`ripr_refresh` sent before the cancelled attempt has unwound. End of input
read during a refresh aborts the analysis the same way and ends the session
without computing past the close; it flushes the refresh reply (a failed,
cancelled attempt) only when no cancellation preceded, because the SDK drops
the reply of a request the client cancelled. A cancellation or end of input
that the transport reads after it admitted the refresh but before the
handler started is kept under that request's id and applies as soon as its
attempt begins; it never carries over to a later refresh. A cancellation that names another request,
or that arrives after the attempt finished, stops nothing. Input is still
read past one held request, so end of input written behind it aborts the
refresh the same way; behind a second held request, end of input is observed
only once the refresh reply is flushed.
For large repositories raise the client's
per-tool timeout (for example `tool_timeout_sec` for the server entry in
Codex's `config.toml`, or `MCP_TOOL_TIMEOUT` for Claude Code).
The workspace's own `ripr.toml` is honored (#6825): refresh resolves it
through the same `load_for_root` the CLI uses — a loaded config runs (the
session profile discloses `loaded` with its `config_identity` and enabled
languages, resolved at startup and replaced by the profile each completed
refresh used, so a `ripr.toml` added, edited or removed while the server runs
shows in status after the next refresh), a config-less root runs built-in defaults including the
zero-config language auto-enable, and a present-but-unreadable or unparseable
config fails the attempt closed with `config_invalid`. Provider
configuration stays unloaded.
The git invocations of a refresh's check (diff load and committed-source
probe) are bounded like `ripr check` (#14386):
`RIPR_GIT_TIMEOUT` in the server's `env` (whole seconds, `0` disables the
deadline) when set, else the same 300-second default. MCP has no
`--git-timeout` flag. An invalid value fails the attempt closed with
`config_invalid`, never a silent default; the environment is read by the
server process, so a fix needs a server restart.
Other git reads, such as the repair-card currentness probe, keep their own
fixed 60-second deadline.

Gap-list responses use `ripr-mcp-gap-list-v5`, including typed refusals.
The prior v1 success schema forbids unknown top-level properties, so the new
`filtered` and `filters` fields required the v2 change; v3 adds the snapshot's
typed `outcome` block (`kind`, a plain label, and the outcome limitation
kinds), so a `partial_with_limitations` run never reads as clean; v4 adds the
independently windowed omission disclosure (`omitted_page`, `omitted_offset`); v5
adds optional `outcome.analysis_status` (`not_analyzed`) and `outcome.clean`
(`false`), present only for a zero-item `no_scope`, `no_changed_lines`
or `no_behavioral_candidates` snapshot, so zero items from an unexamined scope
never read as a clean result (a complete-clean snapshot never carries them;
the fields describe the snapshot's outcome, not its capture source, so a
worktree-source empty-scope snapshot carries them too, while the
committed-specific `empty_scope_hint` stays committed-only; they appear
regardless of filter or offset). Strict v1
readers must rediscover `tools/list`, accept v5 explicitly and validate
against the `outputSchema` advertised under `RIPR_MCP_TOOLS_LIST=full`
(see Slim `tools/list`); callers may still omit all filter
arguments.

All MCP document `schema_version` identifiers, so a client can route and
validate every document the server emits:

| Document | `schema_version` | Producer |
| --- | --- | --- |
| Workspace status | `ripr-mcp-workspace-status-v1` | `ripr_workspace_status` result |
| Session block | `ripr-mcp-session-v1` | workspace status/session documents |
| Snapshot block | `ripr-mcp-snapshot-v1` | snapshot resource |
| Refresh-time attempt document | `ripr-mcp-refresh-v1` | `ripr_refresh` tool result |
| Gap list | `ripr-mcp-gap-list-v5` | `ripr_list_gaps` result |
| Single gap | `ripr-mcp-gap-v1` | `ripr_get_gap` result |
| Gap limitation | `ripr-mcp-gap-limitation-v1` | `ripr_get_top_limitation` result |
| Repair attempt list | `ripr-mcp-repair-attempt-list-v1` | durable attempt discovery |
| Repair packet | `ripr-mcp-repair-packet-v1` | `ripr_prepare_repair` result |
| Repair attempt | `ripr-mcp-repair-attempt-v1` | attempt documents |
| Repair card | `ripr-mcp-repair-card-v1` | `ripr_get_repair_card` result |
| Receipt status | `ripr-mcp-receipt-status-v1` | receipt status documents |

`ripr_list_gaps` returns the snapshot's deterministic bounded working set:
`total` / `eligible` / `selected` / `filtered` counts, selected and complete
serialized bytes, every omitted identity with its reason, the
snapshot/profile/budget identity and selection basis, the echoed `filters`,
and one small summary per selected item. Each summary carries
`canonical_id`, exposure `class`, `language`, `file`, `line`, plus the
commit-time repair-readiness projection (`repair_packet_ready` with its typed
`repair_ineligibility` reason, `null` when ready) — the same
`repair_packet_ready` fact the item's `ripr_get_gap` readiness block reports,
so actionable items sort without one evidence call per candidate. `file` is
the same bare workspace-relative spelling as `ripr_get_gap`'s
`location.file` and the path inside `canonical_id` (for example,
`src/lib.rs`). A location outside the root retains its full stable spelling.
The `file` filter accepts both `src/lib.rs` and `./src/lib.rs`. Selection
is the shared CLI/LSP diagnostic-budget authority over the snapshot's
canonical items; eligibility is the producer's candidate-actionability
predicate captured at projection time, so non-actionable items appear as
disclosed profile-filtered omissions. The adapter never re-ranks,
never truncates silently, and infers no business risk. Overflow is disclosed
with reasons and the continuation route (`ripr_get_gap`). Pass `snapshot_id`
to bind the read to a specific snapshot: a mismatched identity fails closed
with `stale_snapshot` and the current identity.

Optional `file`, `class`, `language`, and `repair_ready` narrow the stored
selection over already-projected commit-time facts before paging
(conjunctive): `file` matches exact, prefix, or trailing-segment paths after
ignoring one leading `./` on both sides. Item paths are relative to the
repository root; an absolute `file` under the workspace root is rewritten to
that relative form (the `filters.file` echo shows the path applied), and any
other absolute path is an `invalid_argument` failure naming the relative form
instead of an empty page. `class` takes an exposure-class wire
token (for example `exposed`), `language` takes a language wire string (for
example `rust`), and `repair_ready: true` (or `false`) selects the
commit-time readiness projection. `selected` stays the full stored-selection
count while `filtered` counts the narrowed set the page walks. With no
`class`, `exposed` items whose `repair_ineligibility` is `seam_already_gripped`
(the shared seam gate found existing tests already check the seam) are left
out of `items` and `filtered` and disclosed as `exposed_omitted` plus an
`exposed_route` hint (both absent when zero or when `class` is given; the
default applies under `repair_ready: false` too). An `exposed` item that is
repair-ready, or unready for any other cause (for example
`seam_inventory_truncated` or `worktree_source_not_committed`), stays listed:
missing or limited evidence is never read as "no action needed". `total`, `eligible`,
`selected` and the typed outcome `kind` still describe the whole snapshot, and
`class: "exposed"` lists them. When every selected item is such an
already-gripped item the list is empty because the gap is closed, and
`outcome.label` says `no test gap found: every finding is already gripped by
existing tests` instead of `findings below` (the `kind` is unchanged). An unknown
`file` value is an empty disclosed page; an unknown `class` or `language` is
an `invalid_argument` tool failure (`isError: true`, see "Argument errors" below)
naming the accepted tokens in `failure.data.allowed` (the echoed token is
truncated to stay bounded). Empty filter strings and non-boolean `repair_ready` values are `invalid_argument` failures too.

Preview languages (#20438): TypeScript, JavaScript and Python evidence is
advisory, and the answers grade it as `ripr check --format json` does. The
refresh `snapshot` carries `preview_languages`, one row per changed preview
language that was analyzed (`language`, `file_count`, `enabled`, `analyzed`,
`why`), also when it found nothing: an empty result there is not a Rust-grade
clean one. `ripr_get_gap` adds `language_status`, `confidence` and
`confidence_why_capped` to a preview finding. In its `evidence`, the verify
command of a nested package is spelled as it runs from the server root,
`(cd -- packages/a && ...)` (#20433). A changed language that was not analyzed,
for example because `ripr.toml` leaves it out of `[languages] enabled`, is
listed in `languages_not_analyzed` on the refresh `snapshot` and the gap list
`outcome` with the same row shape, and `why` names the setting (#20436). All of
these are absent for a Rust diff that Rust analyzed.

Owner opt-outs (#14138): a finding `ripr check` withholds because its changed
owner carries `#[mutants::skip]` is not a canonical item. The id set is
`CheckOutput::withheld_finding_ids`, the set the CLI renderers filter on, so
the list, the `ripr://snapshot/{snapshot_id}` index, `total`, `selected` and
`items` never name it. The gap list and snapshot resource add a top-level
`owner_opt_outs` object, `{"withheld": N, "reason": "owner_mutants_skip"}`,
the same shape `ripr check --format json` emits; the `ripr_refresh` `snapshot`
summary and the `ripr_workspace_status` `last_completed_snapshot` carry it
beside `finding_count` (the producer count, withheld findings included). When
every finding is withheld the object adds `"all_withheld": true` and the
outcome or summary carries `clean: false`, so an empty `items` never reads as
"no gaps". All of it is absent when nothing is withheld. `ripr_get_gap`,
`ripr_get_top_limitation`, `ripr_get_repair_card`, `ripr_prepare_repair` and
their resources refuse a withheld canonical or finding id with the typed
`owner_opt_out` failure (`data.reason`, `data.canonical_id`, `data.finding_id`,
`data.owner`) instead of a document. The withheld set rides the snapshot
identity, so adding or removing the attribute and refreshing moves it.

Paging (#6021): `offset` (default 0) and `limit` (minimum 1) page over the
narrowed items in snapshot order, disclosed through the `page` window
(`offset`, `limit` when caller-set, `returned`, `has_more`, `next_offset`).
Optional tool fields must be omitted to use their defaults: explicit `null`
is invalid for `snapshot_id`, `offset`, `limit`, `file`, `class`,
`language`, and `repair_ready` (#7314). The server
returns an `invalid_argument` tool failure naming the field (`failure.data.argument`);
a null refusal says to omit the field. Correct the argument or omit it and
retry on the same connection.
`offset` must be a whole JSON integer (no fraction or exponent
form) in `0..=M` where `M` is the platform's `usize` width, and `limit` a whole
integer in `1..=500`, the working-set bound `budget.max_items_per_workspace_response`
(#11621; it was `usize::MAX`, which bounded nothing). `data.maximum`, the message
and `data.recovery` all name that one effective
bound; a larger `limit` is refused rather than clamped, so `page.limit` always
echoes a limit the server honors. The `ripr_list_repair_attempts` limit is capped at 256. Each refusal
names why the value missed (negative, not a number, fractional, larger than the largest
accepted integer) and carries `data.argument`, `data.minimum`, `data.maximum`
and `data.recovery` with the accepted range (#9895).
When the whole selection cannot fit one wire response, the default call
returns the first wire-fitting page and `continuation.next_page` names the
`ripr_list_gaps` call that resumes the walk — pinned to the snapshot
identity and the caller filters, so a refresh between pages fails closed with `stale_snapshot`
instead of silently mixing snapshots; walking `next_offset` covers the
selection exactly once. Pages are sized so the complete structured result
(`structuredContent`, per the tool's advertised `outputSchema`) measures
under the 128-KiB response bound, including empty pages whose echoed filters
can overflow the structured envelope while the raw document still fits.
Those pages return the existing typed `result_too_large` refusal with the
current snapshot identity. The omission disclosure no longer makes a listing
unservable by itself (#9360): `omitted_items` carries at most 200 identities
and at most 16 KiB per response (identities embed paths, so the byte budget
is the real bound; the first entry always ships), `omitted_page` (`offset`,
`returned`, `has_more`, `next_offset`) discloses the window, and
`continuation.next_omitted_page` names the `ripr_list_gaps` call that reads
the next window. Each continuation route replays the whole request, advancing
only its own axis: `next_omitted_page` keeps the snapshot pin, filters, item
`offset` and `limit`; `next_page` keeps the requested `omitted_offset`.
Walking `omitted_page.next_offset` covers every omitted identity exactly
once; a past-end `omitted_offset` is an empty disclosed window.

For a lower-replay walk, set `independent_pages: true` on the first call and
save both `continuation.next_page` and `continuation.next_omitted_page` before
following either. The first response still carries both starting windows. The
item continuation puts `omitted_offset` at the total omitted count, so later
item pages have an empty, closed omission window. The omission continuation puts
`offset` at the filtered item count, so later omission pages have an empty,
closed item window. Follow each saved route to its end; discarding either route
can lose identities. Both routes retain the snapshot pin, filters, limit and
opt-in; a refresh that replaces the snapshot refuses the old pin. The omission
inventory remains the selection-wide disclosure, as in the default mode. The
input option changes generated continuation arguments, not the v5 response
schema or default behavior. In every text-content mode, use each route's complete
`arguments` from `structuredContent`. Only a listing whose remaining non-pageable disclosure
(for example an oversized filter echo) cannot fit even one page fails closed
with `result_too_large` naming `ripr://snapshot/{snapshot_id}` as the
identity route. Other tool responses carry the document once at full fidelity:
by default `content[0].text` is the compact JSON serialization, and
`structuredContent` repeats it in every successful response. Each tool has an
`outputSchema` (advertised under `RIPR_MCP_TOOLS_LIST=full`), so a success
never ships without its structured copy, whatever the listing mode: when the complete double-carry envelope does not fit the
id-aware response budget, the call fails closed with the typed
`result_too_large` refusal and that tool's recovery route (#7768) instead
of silently dropping `structuredContent`.

### Text content mode (compatibility decision, #9360)

`structuredContent` is the single complete result and is identical in every
mode. The MCP specification asks a tool that returns structured content to
also return its serialization as a text block so hosts without structured
support keep working, and that is why the default doubles the payload.
Hosts differ in which copy they hand to the model, and a host that feeds only
text content to its model would silently lose the result if the text were a
digest — a worse failure than duplicated tokens — so the lossless copy stays
the default and the token saver is an explicit opt-in per server process:

| `RIPR_MCP_TEXT_CONTENT` | `content[0].text` on a successful result |
|---|---|
| unset, `full`, or any unrecognized value | the compact JSON copy of the document (default) |
| `summary` (ASCII case-insensitive, surrounding whitespace ignored) | a digest, not a copy |
| `brief` (ASCII case-insensitive, surrounding whitespace ignored) | for `ripr_list_gaps`, one line per gap (#11621); for `ripr_get_gap`, the gap's test-author facts one per line (#14327); every other tool falls back to the `summary` digest |

`brief` exists because `summary` shows only counts and identities for a list, so
a text-only host cannot tell which gap is which. A `brief` list is a header
(`ripr gaps: N shown, E eligible, O omitted`), a snapshot and outcome line
with filtered count and page offset, then one line per item,
`<class> <file>:<line> <canonical_id> repair_ready=<true|false:<reason>>`, then,
when `page.has_more`, a `more: call ripr_list_gaps with offset=<next>` line, for
example `weakly_exposed src/lib.rs:259 gap:rust:... repair_ready=false:seam_already_gripped`.
When the omission window has another page, brief text also names its
`omitted_offset` route. Reuse the snapshot and filters; the complete continuation
arguments remain in `structuredContent`. Outcome kind, analysis status, clean
value, and limitation count with up to five limitation names distinguish, for
example, an empty no-scope result from a complete one; absent fields are marked
`absent`, not inferred. Every value is a projection of `structuredContent` with control characters
escaped, so a document string cannot forge a line. It is opt-in, not the
default, for the compatibility reason below: a host that feeds only text to its
model would lose the detail that is not in a line (evidence, discriminators).

A `brief` `ripr_get_gap` (#14327) gives the facts a test author acts on, in
the order the `check --format agent` gap row gives them:

```text
ripr gap: <class> <file>:<line> owner=<owner>. This text is a brief, not a copy: ...
canonical_id: <canonical_id>; snapshot_id: <snapshot_id>
changed: <before> -> <after>; probe: <probe_family>
missing: <discriminator value> (<reason>)
test: <name> <file>:<line> oracle=<strength> miss=<miss|none>: <oracle>
readiness: repair_ready=<true|false> (<reason>); static_limitation: <kind|none>; source: <currentness>
next: <recommended_next_step>
```

It lists up to three `missing` and three `test` lines. When the document holds
more, a `+N more ... entries in structuredContent` line follows. When
`related_tests_total` counts more matches than the document retained, a
separate `+N more related tests matched but not retained in this document` line
says so, because those tests are not in `structuredContent` either. A test
with no oracle reads `none` after its colon. `changed`
falls back to the expression when `before` or `after` is absent and adds `arm
result: <result>` when the document carries `changed_behavior.arm_result`.
The first line's `owner=` reads `causal_attribution.owner`. A finding with no
canonical gap, such as every TypeScript and Python preview finding, has no
causal attribution, so `ripr_get_gap` names its owner as
`changed_behavior.owner` (the producer's probe owner with its `path::` prefix
dropped, absent when none was recorded) and the brief falls back to it
(#19768). `ripr_prepare_repair` copies `changed_behavior` whole, so the key
appears there too. Gaps with a canonical owner do not carry it, so their
evidence digest is unchanged. The `ripr_list_gaps` brief prints no owner.
`missing` falls back to the producer's `missing` prose when no discriminator is
listed, and says `missing: none listed` when neither exists. A gap with no
related test says `test: none related`, and a document with neither the
related-test array nor its count says `test: ?`. An absent value is `?`, an
explicit `null` (`static_limitation`, a test's `miss`) is `none`, and an absent
`next` step is left out rather than written. For a finding on removed code
whose document carries `base_line`, the old-file line of that code, `source`
reads `<currentness> (old line N)`, or `<currentness> (old line N of <old path>)`
when it also carries `base_file`, the old path of a file the diff renamed; `location.line` stays the current-file
position. Identities (`canonical_id`,
`snapshot_id`, file paths) are escaped but never clipped, so they can be passed
back to a tool. Other strings are clipped at 200 characters like the digest.
The following stay in `structuredContent` only: observed values, evidence
prose, the producer's `missing` prose when discriminators are listed, causal
attribution beyond the owner, `delta_kind`, `expected_sinks`, each test's `why`
and relation, `repair_boundary`, `claim_boundary`, `limitations`, and links. Measured with `cargo xtask agent-eval` (routes `mcp` and `mcp-brief`),
the eight `ripr_get_gap` reads across the six scenarios cost 12,294 estimated
tokens as JSON and 3,083 as `brief`, and every scenario is still answered.

Set it in the host's server `env` (for example `"env": {"RIPR_MCP_TEXT_CONTENT":
"summary"}` beside `command` and `args`) only for a host known to read
`structuredContent`. The digest starts with a header naming the schema
version, saying it is not a copy and pointing at `structuredContent` and at
`RIPR_MCP_TEXT_CONTENT=full` for text-only hosts. It then has one line per
top-level field: scalars verbatim (strings longer than 200 characters are
clipped with a marker that points back to `structuredContent`), arrays as
entry counts with the first five `canonical_id` values so a text-only agent can
still call `ripr_get_gap`, and objects as their field names. A gap-list `outcome` object
also shows the same bounded outcome state values described above. It adds and
rewords no fact. Measured over stdio on a real repository (wire bytes of
the whole JSON-RPC line, default then `summary`): `ripr_get_gap` 19187 to 9864
(about half), `ripr_workspace_status` 5475 to 3362, `ripr_list_gaps` (6 items)
7237 to 5607, `ripr_refresh` 2365 to 1916. The saving is largest for
single-item evidence documents and grows with document size; a list page keeps
its leading identities in the digest. An
unrecognized value keeps the lossless default so a typo never shrinks what a
text-only host receives.

If a compact companion would make the admitted envelope exceed its byte cap,
the server keeps the full JSON text for that result. The mode changes only the text companion.
Size admission is measured on the
complete double-carry envelope in both modes, so paging, `result_too_large`
and every other refusal fire at the same boundary whichever mode is set. The
typed-failure result (`isError: true`) and the extra recovery sentence the
status tool adds for an unavailable root are unchanged. The default is
revisited once a host's handling of `structuredContent` is observed rather
than assumed; changing it is a compatibility change for text-only hosts. #11621
considered making `brief` the default and kept `full`: no host-behavior
observation exists in this repository, and a wrong default silently removes
evidence from a text-only agent, while an opt-in costs one `env` line.

### Structured failure remedy

Every typed failure object (`code`, `detail`, `recovery`, `remedy`, `data`)
carries `remedy` next to the `recovery` prose (#11790): `kind` (`command`,
`mcp_tool`, `flags` or an explicit `none`), the `tool` the recovery names (for
example `ripr_list_gaps`), `command`, `alternatives`, `flags`, `fill_in` and
`retry_stated`. It is derived from the `recovery` sentence by the same domain
owner the CLI refusals use and never guesses: a recovery that names no route
yields `none`. `data.next`, where a tool returns one, stays the typed route.
The field set and meanings are in
[OUTPUT_SCHEMA](../OUTPUT_SCHEMA.md#structured-refusal-remedy-remedy-additive-11790-11584).

### Slim `tools/list`

`tools/list` is paid at every session start. Since #13803 the default listing
is slim. In the full listing, about two thirds of it is the ten
`outputSchema` documents, which coding agents do not read; slim omits them.
Nothing else changes:
results still carry `structuredContent` with a `schema_version`, and the
document shapes are the ones this page and `docs/OUTPUT_SCHEMA.md` describe.
MCP makes `outputSchema` optional, so a host that gets none accepts the result
without validating it. A host that does validate results against the schemas
sets `RIPR_MCP_TOOLS_LIST=full` (ASCII case-insensitive, surrounding whitespace
ignored) in the server `env` beside `RIPR_MCP_TEXT_CONTENT`. Any other value,
including the older explicit `slim`, keeps the slim default. The tool
descriptions were also cut to purpose, when to call, safety boundary and
failure codes. Measured over stdio (whole `tools/list` response line):
45,938 bytes before #13803 with schemas; the current listing is about 12 KB
by default and 46 KB with `full`. For the approximate cost of the current default listing, see the
[agent quickstart](../AGENT_QUICKSTART.md). With the schemas gone by default,
each description names the failure codes an agent most needs before calling; the complete `code`
enum stays in the full listing's `outputSchema`. An unrecognized value
(for example a misspelled `full`) is not diagnosed: it serves the slim
listing, so a validating host should check that `outputSchema` is present.

Single-item gap overflow uses one captured-input recovery across the raw
document, tool envelope and resource envelope. Its CLI command retains the
captured repository root, effective base and explicit `--committed` or
`--worktree` source; a later failed request does not relabel that route. The
command analyzes current repository state, not immutable snapshot bytes. CLI
JSON remains bounded: related tests are capped and a large finding array may
omit findings. If the complete recovery exceeds its 4096-byte recovery-text budget,
the refusal explains that literal recovery is unavailable; it never emits a
truncated command.

Failed refreshes preserve the requested source (`source: "committed"` or
`source: "worktree"`) in their MCP retry examples, including default-base,
explicit invalid-base and configuration-repair recovery. Correct the base
without silently changing the source: an omitted `source` takes the default
input selection, which reads saved tracked edits on a dirty tree.

`ripr_get_gap` (and the equivalent resource `ripr://gap/{canonical_id}`)
returns one canonical item's complete bounded evidence bound to its snapshot
identity: identity and location, the changed behavior (expression,
before/after, delta kind, probe family, and for a head-only match arm the
`arm_result` its line names, #14683), causal attribution (canonical gap
owner, behavior kind, probe kind, normalized discriminator), discriminator
availability and the producer's observed/missing evidence, related tests with
oracle kind and strength, the nonnegative `related_tests_total` before the
retained-row cap (the first eight rows in producer order, as in check JSON),
the producer's `evidence` lines without the per-test lines of rows the cap
omits, with `evidence_omitted` counting the dropped lines, and typed
limitation states for anything the producer did not establish. The readiness
block reports the committed producer repair-readiness facts (candidate
actionability, an established discriminator, and a strong directly-related test fix site on a test
surface; for a weakly exposed item that names its missing discriminator, the
weak directly-related test the repair targets; the new test goes beside it
and the edit cage keeps it byte-identical) with the typed first-failing-gate reason when not ready — this
evidence never authorizes an edit by itself — and the repair boundary is
`none_declared` until `ripr_prepare_repair` binds a session transaction;
then the repair-attempt link names that transaction instead of staying an
explicit `null`. A missing field stays a typed state; MCP never fills it
from prose.

#### Reading a cut gap record

When the observed-value cap or the related-test row cap removed something,
`item.full_record` names the complete record and how to read it:

```json
"full_record": {
  "sha256": "<64 hex>",
  "bytes": 61234,
  "next": {
    "tool": "ripr_get_gap",
    "arguments": { "canonical_id": "<id>", "cursor": "record:<snapshot hex>:<record hex>:0" }
  }
}
```

Call `next.arguments`. Each answer has `item.record_chunk` with `offset`,
`text` (at most 16 KiB of the record) and `next_cursor`. Call again with the
same `canonical_id` and `cursor: next_cursor` until it is `null`. The joined
`text` is the compact JSON of the item with neither cap, `bytes` long with the
named `sha256`. After a refresh that changed the evidence, an old cursor is
refused with `stale_snapshot`; read the item again without a cursor. A cursor
the server did not issue for this item is `invalid_argument`. The
`ripr://gap/{canonical_id}` resource shows the same `full_record`; the chunks
are read through the tool. Related-test rows the Rust producer dropped before
the finding (`related_tests_total` greater than the record's rows) are in no
surface of this record.

`ripr_prepare_repair` (`canonical_id`, optional `snapshot_id`) evaluates those
readiness facts for one canonical item and, only when every gate is
established, creates — or replays — one bounded in-memory repair transaction
bound to the current snapshot, the item, and the root identity. The packet
carries a deterministic `repair-attempt-` identity, the fix site (file, line,
oracle), and its `allowed_edit_surface`. For an external test file,
`inline_test_module` is `null`. For an admitted inline test module, it is an
object with string `file`, `module`, and `boundary` fields: only new test
functions inside that module may be added; production code, the module
declaration, and existing tests stay unchanged. The advertised output schema
admits both forms while keeping the packet's top level closed. The packet also
carries the edit-cage `must_not_change` statements, stop conditions, the
before-evidence identity, an empty `command_routes` list with
`command_route_limitation`, the shared non-claims, and the resource links.
The session transaction never gets a receipt and reads `superseded` after the
re-check refresh. A durable receipt needs the CLI: a ready packet's
`next.cli_repair_route` carries the complete before-phase `command`
(`ripr agent repair --gap-id <canonical_id> --base <base> --root . --phase before`)
with `run_from`, `gap_id`, `base`, `phase` and a `note` giving the order: run it
before editing the test, edit, run the `ripr continue` command it prints, then
read `ripr_get_receipt_status` with that attempt id. `base` is the refresh's
explicit `base`, or else the default base the analysis resolved. MCP runs
nothing. The route and `command_route_limitation` are read again on every
prepare call, replays included; the stored packet on `ripr_get_repair_attempt`
carries no route. The route is omitted, and `command_route_limitation` says why,
when the gap id does not resolve to the packet's one repair seam, `HEAD` or the
base no longer names the analyzed commit, the root is below the Git top-level,
the changed seam has no test path or no test file to confine the edit to, an
uncommitted tracked file would make the before phase refuse the start, or
Cargo's `target/` directory is missing or not Git-ignored. The CLI still
rechecks the live workspace when it starts and can refuse for reasons the
server does not read, such as another repair phase holding its lock or an
unwritable `target/ripr`. A
ready packet's `next` (`kind: edit_focused_test`) names the route that closes
the item: `test_goal` carries `missing_discriminator` and
`suggested_assertion`, the same goal `ripr_get_repair_card` projects as
`exact_blocker` and `assertion_goal_detail` (null when the producer names none; `discriminator`
stays the normalized causal token); `after_editing_tests` names `ripr_refresh`
with `source: worktree` and the snapshot's base; and `close_out` names
`ripr_get_gap` on the same `canonical_id`, whose class shows whether the edit
moved the gap. That refresh replaces the prepared snapshot, so the session
attempt then reads `superseded` by design. `inline_test_module`
remains optional in the output schema because an ineligible packet omits it.
An ineligible item returns `isError: true` with `repair_packet_ready: false`,
the typed ineligibility reason, `attempt: null` and a machine-readable `next`
object (`kind` one of `nothing_to_do`, `write_test_by_hand`, `run_cli_repair`,
`change_policy`, `commit_then_refresh`, `await_producer_fact`,
`terminal_static_limit`, or `resume_durable_attempt`; the
`reason`; an `mcp` route or `null`; and, only for `write_test_by_hand`,
an optional `after_editing_tests` refresh; a
`seam_not_found` or `seam_ambiguous` refusal also carries `stub_route`, the
`ripr agent stub --at FILE:LINE --kind FAMILY` command the shared stub resolver
names, guidance that does not make the item repair-ready, omitted when the
resolver names no route, the path would need shell quoting, or the finding line
only has another line's nearest gap; a route for another line on purpose, such
as a changed constant's consumer, adds `stub_route.at_target` with
`requested_line` and `nearest_line`) — no attempt
is created and no field is guessed, and `next` adds no verdict the shared gate
did not produce. For an eligible committed TypeScript-family preview finding
or Python gap, `run_cli_repair` advises the separate gap-bound CLI before
phase in `next.cli_repair_route` (`command`, `run_from`, `gap_id`, `base`,
and `phase`). The `gap_id` is the id the CLI accepts; for a TypeScript-family
item that is the projected `gap:typescript:...` id rather than the item's
probe-shaped MCP canonical id. The nested `mcp` follow-up keeps the item id
MCP can resolve; it does not substitute the CLI-only projected id. Prepare only
offers this hint when the CLI would still select committed history, not
when saved tracked edits make it select the worktree. MCP does not run the
command: `seam_not_found`, `repair_packet_ready: false` and `attempt: null`
still describe the MCP refusal. `terminal_static_limit` marks an `infection_unknown` predicate
item that carries a typed producer static limit: `static_limit` holds the limit,
`mcp` names `ripr_get_top_limitation` and there is no edit-and-recheck route. It
applies only where the route would have been `write_test_by_hand` or
`await_producer_fact`; `change_policy` (seam budget) and `commit_then_refresh`
keep their own routes. `isError` is true exactly when no transaction exists. `nothing_to_do` (an `exposed` seam already gripped) is the closed-gap success state: `isError` stays true by this contract because no repair transaction was created, and the `next.detail` says so; read `next.kind`, not `isError`, to tell it from a failure. The limitation recovery for the same item says nothing remains to do. The reasons
the shared seam-level repair gate behind `ripr repair` contributes are
`seam_already_gripped` (the seam's existing tests already check it),
`seam_gate_refused` (route not ready, cross-language limits, policy
omission or an uncommitted inline test target), `seam_ambiguous` (several seams name the item), `seam_not_found`
(no classified seam names it) and `seam_inventory_truncated` (the repo-wide
seam inventory is truncated by the seam limit, or its completeness could not
be established, so `ripr repair` refuses every item; widen the budget with
`RIPR_REPO_EXPOSURE_SEAM_LIMIT`).
`worktree_source_not_committed` covers a snapshot of either source whose
findings and seam inventory were not shown to read the same Rust bytes, such as
a committed refresh over an untracked Rust file: `ineligibility.detail` names
the cause, and `next` is `commit_then_refresh` over the snapshot's own base.
When that gate refuses an item, its reason is the item's first failing gate,
ahead of the producer-side reasons such as `fix_site_not_established` (the one
exception is a saved-worktree snapshot, #7357, whose withheld verdict is a
snapshot-level fact, so a finding-level gate stays first there), so
`ripr_prepare_repair` and `ripr repair` name the same cause for the same item
(#10718). The producer-side reasons remain for items the gate admits or when
no seam evaluation ran. A producer-side refusal is derived from the committed
source and tests, so its `recovery` and `next` (`await_producer_fact`, route
`ripr_get_gap`) say that `ripr_refresh` on an unchanged tree returns the same
refusal; refresh only after the committed code or tests change. A gate-admitted
weakly exposed item that names its missing discriminator is ready on every
route, and `ripr_list_gaps`, `ripr_prepare_repair`, `ripr_get_repair_card` and
`ripr repair` name the same single test file (the packet's `fix_site` carries
`oracle_strength`). When several related tests qualify, the fix site is the existing test the shared repair gate recommends (`ripr repair`'s "test to extend"); a recommendation outside the item's own high-confidence related tests refuses as `fix_site_not_established` naming that file, and with no recommendation the strongest candidate leads. When the shared gate's only target is a producer-owned new-test proposal (`SeamVerdict::AdmittedProposed`, the target `ripr agent repair --phase before` starts from), the item is ready with that proposal as its fix site: `fix_site.file` and `allowed_edit_surface` name the proposal file the CLI edit cage allows (`selected_target.path`), `fix_site.new_test_kind` is `integration` or `inline_unit`, and `test_name`, `line` and `oracle` are empty (an inline proposal also carries `inline_test_module`). A seam the producer admits no proposal for stays not ready. Prepare packets carry `fix_site.new_test_kind: null` for an existing-test fix site. The proposal path must pass the filesystem-free part of the CLI preflight (plain relative path, `<dir>/tests/<name>.rs` for integration); the file-exists, symlink and owning-manifest checks stay at the CLI start preflight, not at MCP prepare.

The truncation refusal covers repair readiness (`ripr_list_gaps`,
`ripr_get_gap`, `ripr_prepare_repair`). `ripr_get_repair_card` reads the same
completeness fact and, like `ripr agent card`, fails with the typed
`incomplete_inventory` code (and no card) while the inventory is truncated or
its completeness could not be established, so it never reports
`readiness.repair_ready` true over a truncated inventory (#9231).

The same applies to a seam whose inline test target has uncommitted changes:
the shared repair gate refuses it (`seam_gate_refused`), `ripr_get_repair_card`
refuses with `incomplete_inventory` naming the file instead of reporting
`readiness.repair_ready` true, and `ripr_prepare_repair`'s `next` is
`commit_then_refresh` (commit or stash that file, then refresh). Both also name
the route that needs no commit: read the item's evidence and write the test by
hand (#21275). An item whose
`probe:` finding id names no seam is resolved once more by its readable gap id,
the identity `ripr repair` and the card accept (#15307).

`ripr_prepare_repair` creates no session transaction while a live durable
attempt exists for the item's seam (the CLI rule `ripr repair` uses: awaiting
its edit at the current HEAD). It answers the refusal shape with
`ineligibility.reason: durable_attempt_awaiting`, `attempt: null`, an
`existing_attempt` block and links naming the durable attempt, and
`next.mcp` routing to `ripr_get_repair_attempt`; a session transaction would
be superseded by the refresh that follows the edit, and only a durable
attempt can reach `improved` (#15244).
A ready
item whose seam binding is missing, or whose HEAD or durable store cannot be
read, fails closed (`no_snapshot`, `seam_not_found`, or `analysis_failed`) and
creates no session transaction, because a rival attempt could not be ruled out.
A store holding a manifest the inventory cannot read refuses the same way
(`analysis_failed`, naming the unreadable manifests), since its seam cannot be
told. The store is read without holding the session lock; a snapshot replaced
meanwhile refuses with `stale_snapshot` before anything is created.

`ripr_get_repair_attempt` (and `ripr://repair-attempt/{attempt_id}`) reads
one transaction by identity: session transactions answer first; otherwise
the durable attempt store of this workspace root is inventoried through the
shared repair-attempt authority and a valid manifest projects its state,
artifact digest bindings, after-phase bindings, and typed `CommandSpec`
routes when the retained packet carries valid ones — each projected exactly,
with the human display string marked as never execution authority. The
host-local root path is intentionally not projected.

Durable attempt and receipt reads report live HEAD applicability in
`currentness.state` (`current`, `historical`, or `unknown`), `head_current`
and `evidence_head`. This is the shared CLI attempt reading: awaiting ordinary
attempts admit descendant commits; finished evidence requires its exact after
HEAD. Historical or unknown applicability suppresses `next_command` and
`command_routes`. The operational manifest state and retained receipt bytes
remain readable. `after.current` and receipt `currentness.after_current` are
recorded finish-time admission, not live freshness or a test result. This HEAD
check does not establish that dirty working-tree bytes still match the evidence.
At a current HEAD, `next_command` consumes the same selected-attempt action
as `ripr agent status --attempt`: an awaiting attempt offers its after phase,
a finished current result offers none, and a failed or open-gap result offers
the shared new before-attempt command. HEAD equality alone never resumes an
already finished attempt. Retained typed packet routes are projected only for
a current after continuation; they are suppressed for terminal results and
restarts, and are never reconstructed by parsing the restart display string.
Historical and unknown reads retain the existing null-command/empty-route
boundary even when CLI recovery prose can describe starting new work.
Session transactions and supersession resolve under the session lock; durable
filesystem and Git fallback reads run on a blocking worker after releasing it.
The supported stdio transport admits one request until its reply is flushed,
so a refresh queued behind a durable read starts after that reply, and a
durable read written during a refresh is held until the refresh reply is
flushed (only status, liveness, the catalog and a repeated refresh are
answered beside a running refresh). The session `analysis_in_flight` guard is
evaluated at read admission. Offloading preserves the async executor for
timers and teardown; it does not establish concurrent reads or cancellation
of an already running Git read before its existing deadline.

Pass the selected `attempt_id` as the `receipt_id` argument to
`ripr_get_receipt_status`, or read the attempt's `links.receipt` URI.
The attempt document does not have a separate `receipt_id` field.

`ripr_get_receipt_status` (and `ripr://receipt/{receipt_id}`) projects the
current receipt state for one attempt onto the vocabulary `awaiting_edit`, `after_pending`,
`verification_pending`, `improved`, `closed`, `unchanged`, `regressed`,
`limited`, `stale`, `invalid`. Session transactions report `awaiting_edit`
with an explicit `null` receipt; a finished durable attempt with a
digest-bound terminal receipt projects the receipt document with its exact
byte bindings. Terminal status uses the same receipt reading as CLI agent
status: an advisory receipt with improved static grip reports `improved`;
complete unchanged and regressed receipts preserve those movements. A
complete `changed` receipt leaves the gap open and reports `limited`.
Producer-invalid status reports `invalid` first. Recorded stale and
gap-mismatch lifecycle states retain `stale` and `invalid`, including with
incomplete producer status. Other producer-incomplete or unavailable
completeness reports `limited`, even when its recorded static movement is
improved. Advisory regression retains the trimmed, case-insensitive legacy
`static_movement.state` fallback after `provenance.movement` and before
`seam.change`; regression cannot bypass the completeness gate.
Receipt presence alone never reports `closed`; the
existing wire vocabulary remains unchanged. The nested producer document
preserves completeness and movement independently. A historical HEAD weakens
an otherwise actionable status to `stale`; unknown HEAD weakens it to `limited`.
Existing invalid, stale or limited producer states retain their refusal.
RIPR performs no verification and issues no receipt: the external client owns
the edit, the verification execution, and the receipt under its own authority.
A finished durable attempt whose issued receipt records `verification_not_run`
also carries an optional `test_run` object (#16251): the same object `ripr
agent status --attempt <id> --json` emits, read from the same retained record.
It is `not_recorded` when the caller reported no focused run and
`caller_reported` (with `file`, `ran`, `passed`, `failed` and `next_step`) when
the finish retained one; a reported failure is named in `next_step`, and
`edited_test` (#16311) says whether the reported tests included one the
attempt's edit added or changed (`covered`, `not_covered` or `unknown`). It never
changes `status`, and session transactions omit it. The output schema types
every field but does not tie the counts to `status` (no `oneOf`, to keep the
opt-in full listing small): one shared producer emits both shapes, so a
`caller_reported` object always carries the counts and a `not_recorded` object
never does. A consumer that validates that pairing itself should key on
`status`.

The `ripr://snapshot/{snapshot_id}` resource returns bounded snapshot
evidence: the snapshot identity, the typed `AnalysisOutcome`, the full
canonical item index (identities and locations, not evidence), and the stored
bounded-selection summary.

`ripr_get_repair_card` (and the equivalent resource
`ripr://repair-card/{canonical_id}`) projects the bounded repair card
for one canonical item: the same versioned `repair_card.v1` document `ripr
agent card` and the standard language server project, assembled by the shared
application authority from the completed session snapshot — the adapter never
re-derives readiness, identity, currentness, or route state. The analyzed
repository head and the diff-scoped classified seam inventory (each retained
seam owner-discriminated bound to a snapshot item, with its evidence-scope
dirty-state currentness probe) are bound when `ripr_refresh` commits the
snapshot — the adapter never launches git per read — so the card binds the
analyzed head and the commit-time currentness of its snapshot. Each read
re-checks the captured digests of the files the card's evidence is bound to
and refuses with `stale_snapshot` when one changed after the refresh; a HEAD
move or an edit elsewhere waits for the next `ripr_refresh` (#17485). The
document's `currentness.basis` says this, and its one `limitations` entry
points back to these comparison rules rather than repeating them on every
card. The durable attempt
store is plain filesystem state and is re-read live at card-read time, so the
card's attempt block matches `ripr agent status` at that moment; in-memory
session transactions never ride a card. The next-action display binds the
portable root `.` and is presentation only, never execution authority.
The card's `subject.canonical_gap_id` is the bound finding's own id, the same
readable id `ripr_list_gaps` and `ripr_get_gap` return (#8638), so it can be passed back
to those tools (they do not accept the seam-side hash); that hash rides additively as
`subject.seam_content_gap_id`.

For a card whose `readiness.repair_ready` is not true, the result also carries
`finding_guidance` (#11213): the item's `missing` and `recommended_next_step`,
read from the same evidence `ripr_get_gap` serves, plus the `ripr_get_gap`
route. `ripr_prepare_repair` refusals carry the same `finding_guidance`. A card whose
`readiness.repair_ready` is exactly `true` instead carries `repair_route`:
`ripr_prepare_repair` with the item's `canonical_id`, the one MCP step that
starts the repair (the card's own next action is a CLI command). When
the card names CLI routes (`ripr agent packet`, `ripr explain`, `ripr check`),
`mcp_detail_routes` holds one entry naming `mcp_tool: ripr_get_gap` and the
`canonical_id` once, with the unchanged CLI strings in `cli_routes` (#17485;
before, each route repeated the tool and the id in its own entry). That one
call carries finding-level evidence over MCP for every listed route (not the
unbounded CLI packet). None of these fields changes readiness or any verdict.
When the snapshot was refreshed with an explicit `base`, the `ripr explain`
and `ripr check` routes carry it (`ripr explain --base <base> <finding>`,
`ripr check --base <base> --json`, the base quoted like every printed
drill-in), so they replay that analysis in a checkout with no default base;
a default-base snapshot keeps the short routes (#16981). Routes never enter
the card's identity.

## Typed failures

The evidence tools fail closed with structured content (`isError: true` and a
`failure` block carrying `code`, bounded `detail`, `recovery`, and small
structured `data`), never with a partial document. The shared vocabulary:

```text
workspace_unavailable  analysis_failed     unsupported_profile
no_snapshot            analysis_in_flight  stale_snapshot
item_not_found         result_too_large    attempt_not_found
config_invalid         workspace_ambiguous static_limitation
cancelled              superseded          attempt_invalid
seam_not_found         policy_omitted      witness_unavailable
identity_unnameable    budget_overflow     incomplete_inventory
owner_opt_out          invalid_argument    stale_inventory
```

A `--root` with no repository marker is `workspace_unavailable`. Git's own
discovery, `GIT_CEILING_DIRECTORIES` included, decides what holds it: a
directory below a repository root is told to restart at that root, and a bare
repository, or a directory inside one, is told how to add a work tree. The
failure `recovery` of the refresh and evidence tools names the path (withheld
when it is not valid UTF-8); the startup warning, the failure `detail` and the
`ripr_workspace_status` and status-resource text give the same step without a
path. `git init` can still be printed inside a repository that Git refuses to
open: a bare repository under `safe.bareRepository=explicit` or with another
owner, or, when Git cannot run, a bare repository (#20434).

A `resources/read` of a gap, limitation or repair-card URI can also answer
`id_ambiguous`, which is not in the tools' `outputSchema` `code` enum.

Before the first successful refresh the evidence tools fail with
`no_snapshot` and the repair-attempt / receipt reads fail with
`attempt_not_found`; `superseded` is reachable for a session transaction
bound to a snapshot that is no longer current (a transaction still held in
memory carries `data.canonical_id`, `data.item_in_current_snapshot` and a
`data.next` route: `prepare_again` through `ripr_prepare_repair` while the item
is in the current snapshot, with `close_out` naming `ripr_get_gap` for judging
a test edit, `item_no_longer_listed` through `ripr_list_gaps`
otherwise), while superseded tombstones
older than the 64-entry session bound read `attempt_not_found` instead
(oldest-first eviction); `attempt_invalid` reports a
durable manifest that fails canonical validation; `seam_not_found`,
`identity_unnameable`, `budget_overflow`, and `incomplete_inventory` are
reachable on the repair-card read (an item no seam owner-discriminated binds,
an unnameable portable workspace identity, a card over its detail budget, a
truncated or unverified repo-wide seam inventory). The card uses the CLI-pinned
`incomplete_inventory` code, while the list/get/prepare readiness fields keep
`seam_inventory_truncated`. `policy_omitted` is reachable on the same read
(#10718): the card applies the repository's agent policy to the seam's class
exactly like `ripr agent card`, so an already-gripped seam the policy omits
refuses with `policy_omitted` (for a `strongly_gripped` seam the detail and recovery say the change is already pinned and nothing remains to do, not that the policy is misconfigured), and an item the repair-subject resolver maps to
no seam (for example a Python finding, since the seam inventory covers Rust
files only) refuses with `seam_not_found` carrying the CLI's own cause text.
Because the card read resolves the item in the current snapshot first, such an
id is never stale there (an id the snapshot does not hold refuses earlier with
`item_not_found`, which keeps the `ripr_list_gaps`-then-retry recovery). A
non-Rust item or a `static_unknown` finding keeps the CLI's terminal cause; a
listed Rust id the seam inventory resolves to no seam (for example a compound
`while`/`if` condition whose inventory seams name only its sub-expressions,
#16996) is described as current rather than stale. An item the resolver maps
to one seam that the shared repair gate refuses, or to several seams, but that
no seam owner-discriminated binds, keeps `seam_not_found` with the detail
`ripr agent card` gives: the refused seam and the gate's reason (the item's
list row reads `seam_gate_refused`), or the candidate seams (`seam_ambiguous`),
never a bare "no seam binds"; for an `exposed` item whose seam the existing
tests already check, it says the gap is closed and nothing remains to do (#18039). Every other such
`seam_not_found` routes to `ripr_get_gap` and a test written by hand, and
states that re-listing or calling the card again changes nothing
(`remedy.retry_stated: false`).
`ripr_prepare_repair` gives this manual route as `write_test_by_hand` unless
it can advise the separate TypeScript-family or Python CLI start with
`run_cli_repair`.
The MCP policy gate uses the configuration captured at `ripr_refresh`, while
the CLI reads configuration at call time. `witness_unavailable` stays named for
wire stability even though this adapter cannot reach it; the rest stay reserved for the slices that own those
states (they are named now so the wire contract
stays stable). Argument problems on a known tool are `invalid_argument` tool
failures (see "Argument errors"); unknown tools use Invalid Params (MCP: the
`tools/call` method exists; the name argument is wrong) with the available names
in `error.data`, because no tool ran and no tool result exists. The
`tools/call` `arguments` member may be omitted; when present it must be an
object. Null, arrays and scalar values receive a correlated Invalid Params
(`-32602`) response before tool dispatch, including for `ripr_refresh` and
the no-argument status tool. Unknown
methods use Method Not Found (`-32601`, `Method not found: <method>`).
Names through 128 Unicode scalar values retain that exact message and no
error data. Longer names use the first 128 scalar values, mark the message
as truncated, and add `error.data.method`, `method_truncated: true`, and
`method_bytes` (the original UTF-8 byte length before JSON escaping).
Routing still compares the complete method name. This keeps an admitted
long name from replacing Method Not Found with a generic response-limit
error (#13220).
`ripr_list_gaps`
rejects a `language` filter that is not a language wire string (`rust`,
`typescript`, `javascript`, `python`, `perl`) with an `invalid_argument` failure listing the
allowed values, instead of returning an indistinguishable empty page.

### Argument errors are tool results

A model can fix a bad argument only if it sees the error. Many hosts flatten a
JSON-RPC error to an opaque failure and drop `error.data`, so every argument
problem on a known tool (unknown argument name, wrong type, out-of-range
integer, unknown `class` or `language` token, missing or empty
`canonical_id`/`attempt_id`/`receipt_id`, an over-long `base`, a bad `source`)
is returned as a tool result with `isError: true` and the same typed failure
envelope as every other refusal (#11621):

```json
{"isError": true, "structuredContent": {"schema_version": "ripr-mcp-gap-list-v5",
 "failure": {"code": "invalid_argument",
             "detail": "unknown class \"weak\"; allowed: [\"exposed\", ...]",
             "recovery": "correct the named argument as described in `detail` and `data` ...",
             "data": {"argument": "class", "allowed": ["exposed", "..."]}}}}
```

`failure.detail` is the validator's sentence, `failure.data` keeps its
machine-readable fields (`argument`, `expected`, `allowed`, `minimum`,
`maximum`), and `failure.recovery` is the validator's `data.recovery` when it
names one. Still JSON-RPC errors: an unknown tool name, a `tools/call` whose
`arguments` is not an object or whose `name` is missing, a missing `_meta`, a
catalog `cursor`, and resource-read errors, because in those cases no tool ran.

A tool's `snapshot_id` that is not of the form `snapshot:sha256:<64 lowercase
hex>` is an `invalid_argument` failure naming that form (ahead of the escaped
value, so the bounded detail keeps it); a well-formed identity
that is not current stays `stale_snapshot` (resource reads keep their stale
handling). Every caller-supplied value echoed into a failure `detail`
(`canonical_id`, `class`, `language`, `snapshot_id`, `attempt_id`) goes through
one escaping rule: control characters, line and paragraph separators, and bidi
or zero-width format characters appear as visible escapes (`\n`, `\u{202e}`), and the echo is capped at 256
characters (32 for `class` and `language`).

Unknown argument names are echoed exactly up to 128 Unicode scalar values.
Longer names use that prefix in `failure.data.argument`, with
`failure.data.argument_truncated: true` and `failure.data.argument_bytes`
giving the original UTF-8 byte length before JSON escaping. Validation still
compares the complete original key; `failure.data.allowed` remains the full
list of accepted names. The human detail marks truncation and names the
allowed arguments before the preview. This bounds the diagnostic even when
an admitted request contains a key larger than the response limit (#13154).

### Reading errors: the JSON-RPC code is coarse by contract

A `tools/call` typed failure is a successful JSON-RPC response whose result has
`isError: true` and the `failure` block above; it is not a JSON-RPC error. A
`resources/read` typed failure is a JSON-RPC error whose `error.data` carries the
same typed state. In both, the JSON-RPC `error.code` is deliberately coarse
(#9854): it separates only "the id you asked for does not exist" from "the
server is in a state or bound that this request cannot satisfy". Do not branch
retry, refresh, or give-up behavior on `error.code`. Branch on `error.data.code`
(the stable typed kind) and follow `error.data.recovery` (one sentence naming
the next step). `error.data.detail` is bounded human text, and
`error.data.current_snapshot_id` is present on snapshot-aware reads. The
`error.message` sentence is `unavailable <kind> resource: <data.code>`.

The server owns this mapping in one place (`resource_failure`); the table below
lists every `data.code` kind in the shared vocabulary and the JSON-RPC code a
`resources/read` of that kind answers. A test pins the set of `data.code` kinds (equal to the vocabulary) and each
kind's JSON-RPC code (equal to the mapping), so a new or removed kind or a
changed code fails the build until this table is updated. The Class and
recovery columns are guidance and are not test-pinned. The code column is what
`resource_failure` would answer for that kind; for the rows marked tool-path
only it is the mapping, not an observed `resources/read` response.

| `data.code` | resources/read `error.code` | Class | Typical recovery |
| --- | --- | --- | --- |
| `invalid_argument` | `-32603` | caller error; from `resources/read` only for a shared canonical id on the card and limitation resources (see [Shared canonical ids](#shared-canonical-ids)) | fix the argument named in `data.argument` (`data.allowed` lists accepted tokens) and call again |
| `item_not_found` | `-32002` | identity miss (`-32602` for 2026-07-28 peers) | the id is not in the current snapshot; re-list with `ripr_list_gaps` |
| `attempt_not_found` | `-32002` | identity miss (`-32602` for 2026-07-28 peers) | the attempt/receipt id does not exist; list attempts |
| `no_snapshot` | `-32603` | retryable after refresh | call `ripr_refresh`, then retry |
| `stale_snapshot` | `-32603` | retryable after refresh | re-read with the `current_snapshot_id` in `error.data` or refresh; a card refused because a bound source file changed since refresh needs `ripr_refresh` (the id alone still refuses) |
| `analysis_in_flight` | `-32603` | retryable after wait | another attempt is running; wait and retry |
| `superseded` | `-32603` | retryable after refresh | the transaction's snapshot is no longer current; after a test edit read the gap (`ripr_get_gap`), re-prepare only to start another repair |
| `result_too_large` | `-32603` | bound; narrow the request where a narrower read exists | pageable lists: page or filter. Single-item resources and status/repair documents can have no narrower MCP read; follow `error.data.recovery`, which is authoritative. Retrying unchanged cannot succeed |
| `budget_overflow` | `-32603` | bound; narrow the request | the card exceeds its detail budget; use `ripr agent card` |
| `incomplete_inventory` | `-32603` | state; not retryable as-is | the repo-wide seam inventory is truncated or unverified |
| `seam_not_found` | `-32603` | state; not an id miss | no owner-discriminated seam binds the item |
| `id_ambiguous` | `-32603` | state; change the id form | the raw id resolves two ways; use the canonical id |
| `identity_unnameable` | `-32603` | state; not retryable as-is | no portable workspace identity can be named |
| `attempt_invalid` | `-32603` | state; not retryable as-is | a durable manifest fails canonical validation |
| `workspace_unavailable` | `-32603` | operator action | restart with `ripr mcp --stdio --root <repository>` |
| `analysis_failed` | `-32603` | operator action | fix the named cause or pass `base`, then `ripr_refresh` |
| `unsupported_profile` | `-32603` | operator action; tool-path only, not produced by `resources/read` (`ripr_refresh`) | the workspace input is unsupported; resolve conflict markers first, otherwise narrow the diff and retry `ripr_refresh` |
| `config_invalid` | `-32603` | operator action; tool-path only, not produced by `resources/read` (`ripr_refresh`) | repair `ripr.toml` (or an invalid `RIPR_GIT_TIMEOUT` in the server `env`, then restart), then `ripr_refresh` |
| `stale_inventory` | `-32603` | retryable after refresh; tool-path only, not produced by `resources/read` (`ripr_list_repair_attempts`) | re-list the attempt inventory |
| `owner_opt_out` | `-32603` | state; not an id miss (#14138) | the finding exists but its changed owner carries `#[mutants::skip]`, so `ripr check` withholds it and no gap, limitation, card or repair start is served; `data.reason` is `owner_mutants_skip` |
| `policy_omitted` | `-32603` | operator action; reachable on the repair-card read (#10718) | the agent policy omits this seam's class; inspect it with `ripr agent brief --seam-id <seam> --json` |
| `witness_unavailable` | `-32603` | named, unreachable here | reserved for wire stability |
| `workspace_ambiguous` | `-32603` | reserved | reserved for a later slice |
| `static_limitation` | `-32603` | reserved | reserved for a later slice |
| `cancelled` | `-32603` | reserved | reserved for a later slice |

`analysis_failed` is also the code for a contained internal handler panic in
any tool, including a glue panic in `ripr_refresh` (#11116). It names the tool and is retryable:
retry the tool, then `ripr_refresh`; if it repeats, restart `ripr mcp` and
report the stderr panic message. A glue panic in `resources/read` or
`tools/list` answers a `-32603` JSON-RPC error with `error.data.code`
`analysis_failed` and the session keeps serving. The `initialize` handshake
runs inside the SDK before the service loop and is not covered.

Genuine invariant failures are different: the server could not build or
serialize a result it should always be able to build (`serialize workspace
status`, `serialize resource`, `serialize typed failure`, `invalid status
projection`) or a response exceeded the transport byte cap. These answer
`-32603` with no `error.data.code` (the byte-cap fallback carries only
`maxResponseBytes`). Within `-32603`, the absence of `error.data.code` is how a consumer tells an
invariant failure from a typed state (an unknown resource URI at `-32002` and
protocol-level argument errors at `-32602` also carry no `data.code`); it is not retryable by refreshing, and is
a server defect worth reporting. Argument problems on a known tool are
`invalid_argument` tool failures, not `-32602`.

## What it does not do

It does not edit source, execute verify commands or mutation testing, run
verification or issue receipts, or create durable repair attempts (durable
attempt creation stays CLI-owned; the adapter's session transactions are
in-memory and its durable-store reads are read-only). A prepared transaction
never authorizes an edit, a command, or a merge by itself — the external
client's approval and sandbox policy remains authoritative. It does not
load project-local provider configuration, embed a model, or offer a
remote transport (the workspace's own `ripr.toml` is honored by
`ripr_refresh`, as described above). It does not watch the worktree: the snapshot is current as
of its completed `ripr_refresh`, so refresh again after edits. The session
is in-memory; restarting the server drops the snapshot and every session
transaction unless a new refresh commits one.

An invalid root does not stop the server. Status reports
`workspace_state: "unavailable"` with a `root.error_code`, and the tool result
adds a second text content item that names the cause and the recovery
(restart with `--root <repository>`). An unknown resource URI is
rejected with the valid static URI and all six resource templates in the
human-readable message. The same routes remain available separately in
`error.data.available` and `error.data.resource_templates`. Templates require
valid resource identities; listing a template does not promise its resource
currently exists. Recognized snapshot, gap and repair resource routes retain
their typed missing/stale-identity errors without the generic route list.
Identity misses on those routes (`item_not_found`, `attempt_not_found`) keep
resource-not-found: a client that negotiated an older protocol version gets
`-32002`; current clients get Invalid Params (`-32602`). Every other typed
resource failure is a server state or a bound, not an identity claim —
`no_snapshot`, `stale_snapshot`, `analysis_in_flight`,
`workspace_unavailable` and `result_too_large` answer Internal Error
(`-32603`) on every protocol version, with the same human sentence, the
same structured recovery routes, and the stable typed state in
`error.data.code` in both lifecycles.
The instructions (returned by both `initialize` and `server/discover`) and the
tool descriptions state positively what each tool returns, its bounds, and
what it does not do. Protocol errors keep standard JSON-RPC codes. The pinned
official Rust SDK owns negotiation, dispatch, correlation and cancellation.
Every message that cannot be typed is answered, so a client never waits on
silence: syntax-invalid JSON (including nesting past the parser limit) receives
Parse error (`-32700`, null id) and well-formed JSON that is not a request the
SDK can type (null or fractional id, wrong `jsonrpc` version, missing method)
receives Invalid Request (`-32600`); the transport then reads the next frame.
For a well-formed JSON object with a string `method`, a transport-level
Invalid Request reply preserves a string or integer `id` when its
JSON-serialized form is at most 16 KiB. Otherwise the reply carries
`id: null`. A request ID above that limit is never echoed; the server
answers `-32600` and continues reading the session. An over-cap input
message is discarded and answered with `-32600`, retaining its ID only
when it can be recovered from the first 4 KiB; otherwise the ID is null.
The oversize reply states the limit in bytes (`262144`).

A request before the handshake that lacks the inline `_meta` keys answers
`-32602` naming the missing keys and both lifecycles: send `initialize`
(then `notifications/initialized`) or put the keys in `params._meta`. A
malformed `initialize` names the offending field (`protocolVersion`,
`capabilities` or `clientInfo`) instead, before or after a handshake. A
`tools/call` without a string `name` or with non-object `arguments`, and a
`resources/read` without a string `uri`, answer `-32602` saying what to pass.
An `initialize`, `tools/call` or `resources/read` whose `params` is present,
not `null` and not an object (for example an array) stays `-32600` with its
request id, and the message names the object shape to send. `params: null`
decodes as absent params and gets the `-32602` reply above.

Incoming messages are capped at 256 KiB. The complete serialized JSON
response is capped at 128 KiB, with its newline delimiter appended
afterward, so an output frame is at most 128 KiB plus one byte. Tool and
resource envelopes reserve the actual serialized request ID and fixed
JSON-RPC overhead before they are sent. An envelope that exceeds that
budget returns the typed `result_too_large` refusal. The writer retains a
generic bounded-error fallback for responses that still exceed its cap;
a response or fallback that cannot be encoded ends the session with an
operational error.

Partial input and output retain their state when an I/O future is
cancelled. Clients must await replies before closing stdin: EOF ends the
SDK service. Stdout carries only protocol messages; operational errors
go to stderr. When the transport starts with an unavailable workspace,
it emits one startup warning and remains available to report
`workspace_unavailable`.

Clients can use the initialize lifecycle, including `2025-11-25`, or
the `2026-07-28` discovery lifecycle. Discovery requests carry
`io.modelcontextprotocol/protocolVersion` and
`io.modelcontextprotocol/clientCapabilities` in `params._meta`;
unsupported inline versions are refused. Initialize sessions answer
`ping` with an empty result, including when the request carries that
metadata. Discovery sessions reject `ping` with Method Not Found.
A second well-formed `initialize` on an initialized session receives
`-32600` with an already-initialized message, and the session keeps
serving.
