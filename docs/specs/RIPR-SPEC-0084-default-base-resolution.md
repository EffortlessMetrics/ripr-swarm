# RIPR-SPEC-0084: Default Base Resolution

Status: proposed

Owner: product / swarm

Created: 2026-06-12

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #1144 — bare `ripr check` errors raw when origin/main is absent
- #4319 — `--base` beside `--diff` silently asserted on explain/context, and
  `--diff -` at an attached prompt looked like a silent hang

Linked PRs:

- None yet

Support-tier impact:

- No tier change. This spec fixes a fail-open raw git error into a
  fail-closed named actionable message, and adds smart default-base
  resolution so `ripr check` works on `master`-default, no-remote, and
  fork repos without user intervention. It does not promote any feature
  to a higher support tier, does not change pass/fail authority, and does
  not alter what the analyzer classifies.
- The resolution is transparent when a base is found (analysis runs as
  before). The named message fires only when nothing resolves — it does
  NOT claim a clean or empty analysis result. Claim boundaries remain
  governed by the canonical ledger in [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- Update `policy/process_allowlist.txt` to reflect the new `Command::new`
  surface in `load.rs` (three production helpers + test-module setup).
- No new crates, binaries, dependencies, parsers, runtime executors, or
  LSP servers introduced by this spec.

## Problem

`ripr check` with no `--base` flag defaults to `origin/main...HEAD` as the
git diff range. In repos where `origin/main` does not exist — a fresh `git
init`, a `master`-default repo, a repo with no remote, or a fork whose
default branch differs — bare `ripr check` fails with a raw git error:

```
ripr: git diff failed: fatal: ambiguous argument 'origin/main...HEAD': unknown revision or path in the working tree.
Use '--' to separate paths from revisions...
```

This is a first-use blocker: a new user's very first `ripr check` on a
repo that does not have `origin/main` gets a confusing low-level git error
instead of guidance. `ripr doctor` recommends `ripr check --base
origin/main`, which has the same hardcoded assumption.

This extends the #1111 honesty theme (raw errors that mislead) to the
default-base-resolution case. Scoped separately from RIPR-SPEC-0083 (which
handles the empty-result-no-scope case; this handles the unresolvable-base
case).

## Behavior

### Scope of the fix

The smart resolution applies ONLY when the caller did NOT provide an
explicit `--base` flag (i.e. `base: None` at the `load_diff` call site).

When `--base X` is explicitly given and X is unresolvable, the existing git
error is kept — it names the ref the user chose and is actionable. Silent
substitution of an explicit ref would produce wrong findings without warning,
which is worse than a clear error.

The same resolution covers every command that diffs committed history
(#3952): `ripr diff`, `ripr first-pr` and `ripr pr-evidence` resolve an
omitted `--base` through `resolve_effective_base` rather than defaulting to
`origin/main`. Where nothing resolves, `first-pr` and `pr-evidence` fail
with the named message below and record no base; `first-pr` still writes its
own recovery packet when the root is missing or is not a Git work tree.

### Default-base resolution order

When base is `None`, the following candidates are tried in order. Each
candidate is verified with `git rev-parse --verify --quiet <ref>` before
use so a candidate that does not genuinely exist is never selected.

1. `git symbolic-ref --quiet refs/remotes/origin/HEAD` — the remote's own
   default-branch pointer (e.g. `refs/remotes/origin/master`). Convert to
   tracking-ref form (strip `refs/remotes/` prefix). Works for
   `master`-default, renamed, and fork repos without user configuration.
2. `origin/main` — explicit remote-tracking fallback.
3. `origin/master` — explicit remote-tracking fallback.
4. `main` — local branch fallback (no remote scenario).
5. `master` — local branch fallback (no remote scenario).

The first candidate that passes verification is used as the diff base.

### Fail-closed named message

When NONE of the above candidates resolves (e.g. a repo with no commits,
no branches, or a detached single commit with no base), `ripr check`
returns a named, actionable `Err` rather than a raw git error or a silent
empty result. The message is:

```
could not resolve a default base (no origin/main, origin/master, or local main/master found).<context> Pass `--base <ref>` to diff against a specific ref, set `analysis.base_ref` under `[analysis]` in ripr.toml to keep one, or run `ripr pilot --root .` for whole-repository exploration.
```

`<context>` is empty or one sentence naming the repository fact that
explains the failure, checked in this order: HEAD has no commits yet; the
clone is shallow and never fetched a base branch (name `git fetch
--unshallow` and `fetch-depth: 0`); other branches exist (name up to five,
never the current branch, with a `--base` example); the current branch is
the only one. A Git probe that fails to run adds no context rather than a
guessed cause. When `remote.origin.fetch` holds only named-branch refspecs
(a single-branch clone, which `git clone --depth N` creates), the context
names `git remote set-branches origin "*"` before the fetch: in a shallow
clone it replaces the plain unshallow advice, and in a full clone it
precedes the branch list, because no fetch there ever creates another
branch's `origin/<name>` (#14104).

When an `origin` remote exists but `refs/remotes/origin/HEAD` does not (a
repository built with `git remote add`, which never writes the pointer `git
clone` does, and where a later fetch did not create it either: Git before 2.48
or `followRemoteHEAD=never`), the context ends with the literal next steps `git
fetch origin` followed by `git remote set-head origin --auto`. The fetch comes
first because `set-head --auto` refuses when the default branch's tracking ref
was never fetched. Together they create `origin/HEAD`, so a bare check, such as
a pre-commit hook that cannot pass `--base`, resolves the remote's default
branch. The `--base` example is kept, and the sentence is omitted when there is
no `origin` remote.

A damaged repository is not a missing base. When the `HEAD` probe itself
fails with a Git `fatal:` line (exit 128, for example a corrupt
`.git/packed-refs`), the default-base failure is the unreadable-repository
refusal: Git's own reason plus the repair naming the file to correct or
restore, typed as an unusable repository root (`repository_root_unusable`),
never "no commits yet" and never `base_unresolvable` (#10566). A quiet exit 1
alone does not establish an unborn `HEAD`: corrupt loose refs, recursive ref
cycles and inaccessible refs can answer identically. The recursive
`git symbolic-ref --quiet HEAD` probe must also successfully name a branch
ref before the first-commit recovery is offered. Its fatal failures retain
Git's reason, advise inspecting `HEAD` and restoring its referenced metadata
or read access, and use `repository_root_unusable` with repair route
`analysis/repository-root`. Unanswered or unexplained probes never justify a
first-commit suggestion. A truly unborn branch retains `base_unresolvable`
and `analysis/base-resolution`. Both refusals exit 2 and emit no consumable
analysis. Concurrent ref mutation between probes is not a snapshot guarantee.

Doctor uses the same HEAD discriminator: damaged metadata is a failed
`git_head` check with Git's reason and metadata/access recovery, never an
unborn advisory. Its completed diagnosis exits 3 and its canonical action
names `git_head` recovery without a runnable check command. A genuine unborn
branch remains advisory and exits 0 when other checks pass (RIPR-SPEC-0007).

This message explicitly says the analysis did not run (unlike "No probes
found", which means the analysis ran and found nothing). It names the
problem and the two remediation paths.

When an explicit or resolved base exists but `<base>...HEAD` has no merge
base, the Git failure text is kept and followed by its cause: a shallow
clone (repair: `git fetch --unshallow`, or `fetch-depth: 0` on
`actions/checkout`) or unrelated histories (repair: a `--base` on HEAD's
history). An explicit base that does not resolve in a shallow clone names
the unshallow repair; in a single-branch shallow clone, a base that needs a
branch (a branch name, or an ancestor offset whose anchor is absent such as
`origin/main~1`) names the widening step first and fetches `origin`
explicitly, while an offset of a present commit (`HEAD~1`) keeps the
depth-only repair (#14104); otherwise the repair follows the repo's own remote
configuration (a remote-qualified ref names its configured remote, a
remote-less repo gets the add-remote step) instead of prescribing `origin`
(#5252 item 8).

When the missing ref already exists locally as a remote-tracking ref, the
repair names that ref instead of re-prescribing the fetch that created it
(#8652). Every configured remote is probed locally (no network) as the full
`refs/remotes/<remote>/<ref>` ref — never the short `<remote>/<ref>`
spelling, which a tag or local branch of that name can shadow. The
suggested `--base`/`--head` value is the short `<remote>/<ref>` when Git
resolves that short name to exactly the probed ref, and the full ref when a
tag or local branch shadows it (#15484). Exactly one candidate
is named as the followable advice; several candidates are all named
without picking one. A nested branch name (`feature/topic`) probes the
same tracking forms before its first segment is treated as a remote
qualifier; explicit `refs/...` paths and rev expressions never probe.

A missing ref spelled as 7 to 64 hex digits, or as `v` followed by a digit,
is answered before the shallow and branch arms, because no branch fetch brings
in a bare commit or a tag (#15484). A full-length commit id names
`git fetch <remote> <id>`; an abbreviated one names the full-id form, since
Git fetches commits only by full id; in a shallow clone both also name
`git fetch --unshallow <remote>`. A version tag names `git fetch --tags
<remote>`. The remote is the only plain configured remote, else `origin` when
configured, else a `<remote>` placeholder; a repository with no remote is told
that no fetch can supply the ref. A name of either shape that already exists
as a fetched remote-tracking ref (a branch called `v2`) keeps the
remote-tracking advice below. Other names keep the branch advice.

In a repository with no commits and no refs at all, no revision can resolve, so
the repair says the repository has no commits yet and to commit once instead
of asking for a spelling check or a remote (#13664). For `--base HEAD` it
names the shared first-commit route instead: analyze the files you have `git add`-ed, as
they are now in the working tree (unstaged edits included, untracked files
skipped), with `ripr check --root <root> --base HEAD --worktree`, or commit once first,
the same route doctor, init and the default-base failure print (#16959). A
repository that has other refs keeps the spelling and remote advice.

A `--base` or `--head` value that contains `..` is a revision range
(`main..HEAD`, `main...HEAD`, `main..`), which Git never allows inside a ref
name, so it is answered as a range before any spelling, depth or remote
advice: the refusal says the flag takes one revision and that ripr builds the
range itself, and names the value to pass, the range's start for `--base` and
its end for `--head` (#14238). An end is quoted as a command only when it is
non-empty, not option-shaped and spelled with revision characters alone;
otherwise the advice names the end in words. The separator is read only where
Git reads one: dots inside a commit-message search (`<rev>^{/text}` up to its
closing brace, `:/text` to the end of the value) and a leading-colon path are
free text, so `HEAD^{/wip..done}` is one revision while `HEAD^{/fix}..HEAD`
is a range. The analysis still does not run (exit 2).

Commands that take both revisions (`diff`, `review-comments`) verify the
head the same way: an unresolvable `--head` fails with ripr's named message
and a `--head <ref>` repair, never git's `ambiguous argument` advice. They
load `<base>...<head>` through the same pinned diff presentation as
`check`, so repository `color.diff` or `diff.submodule` settings cannot
empty or widen the changed-line set (#4538). A symlink section (mode
`120000`) is a link target, not source text: the parser records no changed
file or changed lines for the link path, keeps the regular-file half of a
type change, and resumes normal parsing at the next file boundary (#4577).
`first-pr` names the same
no-merge-base cause and, in a shallow clone, offers `git fetch --unshallow`
as its next command.

The shared Git diff byte owner pins `--ignore-submodules=dirty` for committed,
worktree, range and PR-evidence loads (#8209, #15101). Ambient `diff.ignoreSubmodules`
and `submodule.<name>.ignore` settings cannot hide a changed gitlink before
the existing skipped-submodule disclosure sees it. Submodule contents are
still not analyzed; no source probes are invented for the pointer.
The existing default-source and tracked-edit status probes pin the same option,
so an ignored unstaged pointer cannot select committed history or clean-tree
doctor guidance before the diff loader runs.
The existing PR-evidence path inventory uses the same inclusion option, keeping
its changed-file count aligned with retained gitlinks in the packet diff.

### Honesty bar

- A resolved base MUST genuinely exist (`git rev-parse --verify` must
  succeed). The helper never substitutes a base that does not exist.
- The named fail-closed message MUST NOT claim a clean or empty analysis
  — it says "could not resolve a base" (analysis did not run).
- An explicit bad `--base X` keeps a clear git error (user chose that ref).
  Auto-resolution does NOT fire for explicit inputs.

### Diff-input contracts (#4319)

- On the fresh-run path, `ripr explain` and `ripr context` reject an
  explicit `--base` combined with `--diff` at parse time, in either flag
  order and before any pipeline run: the loader gives `--diff` precedence
  and never validated `--base` beside it, so both flags silently analyzed
  one input while appearing to assert the other. Beside `--from`, both
  flags remain scope assertions verified against the recording
  (RIPR-SPEC-0140) and do NOT conflict.
- A `--diff -` command run with an attached terminal prints a one-line
  stderr disclosure before the loader blocks on stdin, so the documented
  `git diff origin/main | ripr check --diff -` right half alone no longer
  looks like a silent hang. The disclosure is owned by the cli adapter
  (`check`, `explain`, `context`), gated on `IsTerminal`; the analysis
  loader stays silent so library callers of the public API never receive
  CLI-branded stderr text, and piped, redirected, or captured stdin stays
  byte-identical. A shared emitter test injects the terminal state and
  captures the actual emission callback, pinning exactly one note for
  terminal stdin and none for piped stdin or file sources. This observes
  the production decision and emission path without assuming a PTY is
  available. The real terminal-detection/stderr adapter still requires a
  terminal spot-check; piped silence and successful JSON analysis are
  pinned end-to-end by a subprocess test. Its stdin writer, child completion
  and output drains share a 30-second deadline and the shared `OwnedProcess`
  termination/reap authority. Forced early exit and stalled-child controls
  exercise bounded write-error and timeout returns without unbounded thread
  joins. Those controls alone do not independently witness fixture startup
  or OS-level reaping; explicit owning cleanup is separately source-reviewed.

### Default base equal to HEAD

When no scope is given and the result is empty, `ripr check` resolves the
default base and `HEAD` again after analysis. If each resolves to the same
commit (typically a clone of a feature branch, where `origin/HEAD` tracks the
checked-out branch) and another branch could serve as a usable `--base`
(the exception below), it writes one line to stderr stating that observation,
that the empty result alone is not a clean pass, and naming `--base`. The two
resolutions are later observations, not the analyzed snapshot, so the line
does not attribute the cause of the analyzed range; stdout and JSON are
unchanged.
The warning is silent when either commit fails to resolve, when the commits
differ, and whenever the scope is explicit (`--base`, `--diff`,
`--candidate-tree`, `--worktree`). It is also silent when no other branch
could serve as the advised base (#7644): only a branch whose
`<branch>...HEAD` range contains changed files within the analyzed
root counts, so an alias at
`HEAD`'s commit (such as a fresh clone's remote-tracking counterpart) or
a range that restores the same tree yields the same empty result, and the
Start-here action owns the remediation instead.

### Non-Git root refusal keeps its remedy (#11408)

The not-a-work-tree refusal leads with the remedy (run from inside a
repository or pass `--root <path>` to one; `ripr pilot --root .` works
without Git history) and trails the root path. The LSP shows it as a
`window/showMessage` warning bounded to 240 characters, so an over-long
root is the part shortened, never the remedy. A short failure message is
shown unchanged.

### Offline partial clone is not object damage (#14799)

ripr makes no network requests. A blob-filtered (partial) clone stores only
the contents it checked out, so a diff against an older base makes Git fetch
the missing contents on demand from the clone's promisor remote. When that
fetch is refused (`could not fetch <oid> from promisor remote` on a Git
`fatal:`/`error:` line), the refusal names the partial clone and the
unreachable, refusing, or object-less remote, and offers re-running where
Git can reach that remote or analyzing a full clone. It is classified before
the object-damage repair, because Git's transport line ("Could not read from
remote repository") would otherwise match a damage marker and send the user
to `git fsck` for a healthy store. Every ripr Git invocation sets
`GIT_TERMINAL_PROMPT=0` and `GCM_INTERACTIVE=never`, so Git neither prompts
on the terminal nor opens a Git Credential Manager window; a user-configured
`GIT_ASKPASS`/`core.askPass` helper is left in place (CI token helpers rely
on it) and is outside this guarantee; a `core.askPass` that only the
repository's own configuration defines is reset (#17489). Everyday commands (`doctor`, `check`,
`pilot`, `first-pr`, `cache status`, `help --json`, `init --ci github`)
complete with the network sealed.

### Repository-defined git helpers do not run (#14242)

A `.git/config` that arrives with an extracted archive or a nested
repository can name programs for Git to run. Every ripr Git invocation
resets each `filter.<driver>.clean`, `.smudge`, `.process` and `.required`
key that the repository or worktree configuration defines to the value the
user's own system or global configuration gives it, or to nothing, and sets
`log.showSignature=false` so `gpg.program` is not run on `git log`. A driver
the user installed globally keeps working, including a `required` key
written with no value, which stays true. The listing is read before each
call and is not cached, and runs inside the caller's deadline (a zero deadline
starts no listing). A call that cannot run a filter driver starts no listing
at all: the root probes and the `cat-file --batch` object session are among
them, so each waits no longer than its own deadline, and a zero-budget object
session enforces zero itself. An inherited `GIT_CONFIG` is removed so the listing
reads the same configuration the call does. When the filter listing cannot be
read, is ended by a signal, is truncated, or names a driver that cannot be reset on the command
line, ripr does not run Git in that repository (Unix proof).

The same reset covers the programs a partial clone's on-demand fetch of a
missing object reads (#17489): a repository-defined `core.sshCommand` becomes
the user's value, else the user's exported `GIT_SSH` program (single-quoted for
the shell, since `core.sshCommand` outranks `GIT_SSH`), else plain `ssh`;
`core.askPass` becomes the user's value or none, and
repository credential helpers are cleared before the user's own
`credential.helper` and `credential.<url>.helper` entries are added back in
their original order. Every call also sets `GIT_ALLOW_PROTOCOL=https:http:ssh`
unless the user exported one, which overrides every `protocol.*.allow` key:
a `file://` promisor (whose `remote.<name>.uploadpack` and own configuration
would run on this machine), an `ext::` command and a `git://` proxy are
refused, and a `file://` partial clone gets the partial-clone message above.
A call that starts no listing (`rev-parse`, `merge-base`, `config`,
`ls-tree`, `check-ignore`, index-only `ls-files`) cannot reset those keys and
never needs a missing blob, so it sets `GIT_NO_LAZY_FETCH=1` and, for a Git
that predates that variable, an empty `GIT_ALLOW_PROTOCOL` that replaces any
exported list (Unix proof).

A populated submodule's own configuration is never read for a program to run
(#15101): every diff and status call passes `--ignore-submodules=dirty`, so
Git compares the submodule's checked-out commit with the recorded gitlink but
starts no `git status` child inside the submodule. The alternative, extending
the filter pins to each populated submodule, was rejected: it adds a
configuration listing per submodule (recursively) to every call and still
leaves any other helper class the child might read. The cost is that
uncommitted edits inside a submodule are no longer disclosed as a skipped
pointer; a moved submodule commit still is (Unix proof).

### Configured base (`[analysis] base_ref`, #17771)

A repository whose trunk is neither `main` nor `master` and has no
`origin/HEAD` names its comparison base once: `[analysis] base_ref = "develop"`
in `ripr.toml`. The default-base resolver (`resolve_default_base_typed`, the
one owner every consumer calls: check, pilot, diff, doctor's base-readiness
line, the language server's default base and MCP refresh) consults it first:

1. an explicit `--base`/`--diff` (or the editor's `baseRef`) never reaches the
   resolver, so it wins;
2. otherwise `analysis.base_ref` replaces the candidate search below;
3. otherwise the candidate search above runs unchanged.

CI is not a tier: a pull-request job resolves the same default as a local run
(#17756). A configured ref that names no commit is refused, never replaced by
the candidate search: the `base_unresolvable` message names the
`analysis.base_ref` key and `ripr.toml`, and gives the literal next steps
(`git fetch origin refs/heads/<branch>:refs/remotes/origin/<branch>` for an
`origin/<branch>` value; for a bare name
`git fetch origin refs/heads/<branch>:refs/heads/<branch>` or
`analysis.base_ref = "origin/<branch>"` after the first fetch above; correct or
remove the key; or pass `--base`). Every fetch names its destination, because a
plain `git fetch origin <branch>` writes only `FETCH_HEAD` in a single-branch
clone, and each carries `git -C <root>` when `--root` is not the current
directory, so the repair acts on the analyzed repository. The message says the value came
from `ripr.toml` but does not print the file's path.
When `ripr check` uses the configured base it prints one stderr line saying
the base came from `analysis.base_ref` in `ripr.toml`; stdout and machine
formats are unchanged. A `ripr.toml` that is discovered but cannot be used (a
symlink leaving the repository, which the loader also refuses, or an
unreadable or invalid file) is not skipped: the resolver returns a
`base_unresolvable` error naming `ripr.toml`, with the literal next steps
`ripr config validate` and `--base <ref>`; only a missing file or one without
`base_ref` reaches the candidate search. `pr-evidence` resolves from its
`--root`, so a subdirectory's own `ripr.toml` governs. The key's grammar
(non-empty, no whitespace, control or invisible format characters, no leading
`-`) is validated at parse time, and the config error
does not echo the configured value.

### Non-claims

- The configured base is read from the working-tree `ripr.toml`, so a pull
  request can change its own comparison base; the key is a convenience for
  honest repositories, not a policy boundary.
- This spec does NOT auto-run the suggested scope or pick an arbitrary ref.
- This spec does NOT change the analysis result when `origin/main` already
  exists (the normal existing path is unaffected).
- This spec does NOT change the exit code semantics for the explicit-base
  error path.
- This spec does NOT change what the analyzer classifies.

## Required Evidence

- `git symbolic-ref --quiet refs/remotes/origin/HEAD` output for
  candidate 1.
- `git rev-parse --verify --quiet <ref>` exit code for each candidate.
- Integration tests with real temp git repos for each resolution path and
  the fail-closed path.

## Non-Goals

- Auto-fetching missing remote refs before resolving.
- Resolving non-standard branch names beyond the five candidates above.
- Changing behavior when `--base` is explicitly provided.
- Runtime mutation testing, coverage measurement, or correctness claims.

## Inputs

| Input | Required? | Purpose |
| --- | --- | --- |
| `base: Option<&str>` in `load_diff` | yes | Determines whether auto-resolution fires |
| `git symbolic-ref --quiet refs/remotes/origin/HEAD` | conditional | Remote default-branch pointer (candidate 1) |
| `git rev-parse --verify --quiet <ref>` | yes per candidate | Verifies each candidate before use |

## Outputs

| Output | Notes |
| --- | --- |
| Resolved base ref string | Used as the diff range base; transparent to the caller |
| Named actionable error | Returned when nothing resolves; says "could not resolve" not "found nothing" |

## Acceptance Examples

1. **`master`-default remote (origin/HEAD → master)**: `git init` +
   commit + `git update-ref refs/remotes/origin/master HEAD` +
   `git symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/master`
   → bare `ripr check` resolves `origin/master` (no raw git error).
2. **No remote, local `main` branch**: `git init` + commit, no remote refs
   → bare `ripr check` resolves local `main` (no raw git error).
3. **No commits, no remote, no branches**: `git init` only, no commit →
   bare `ripr check` returns the named actionable message ("could not
   resolve a default base"), NOT a raw `git diff failed` error.
4. **Explicit bad `--base` kept as-is**: `ripr check --base
   nonexistent-branch` → clear git error naming `nonexistent-branch`, NOT
   the auto-resolve named message (explicit ref path is untouched).
5. **Normal `origin/main` repo (unchanged path)**: existing repos with
   `origin/main` continue to work identically.

## Test Mapping

- `crates/ripr/tests/hostile_repos.rs::submodule_ignore_settings_cannot_hide_pointer_changes`
- `crates/ripr/src/analysis/diff/load/tests.rs::resolve_default_base_uses_origin_master_when_symbolic_ref_points_there`
- `crates/ripr/src/analysis/diff/load/tests.rs::resolve_default_base_uses_local_main_when_no_remote`
- `crates/ripr/src/analysis/diff/load/tests.rs::resolve_default_base_returns_named_error_when_nothing_resolves`
- `crates/ripr/src/analysis/diff/load/tests.rs::explicit_base_is_used_as_is_without_resolution`
- `crates/ripr/src/analysis/diff/load/tests.rs::load_diff_from_file_returns_content`
- `crates/ripr/tests/cli_smoke.rs::history_commands_resolve_the_default_base_without_origin`
- `crates/ripr/src/lsp/backend/bounded_failure_message_tests.rs::non_git_workspace_warning_keeps_the_remedy_inside_the_bound`
  — positive: a long root keeps the remedy inside the 240-character bound.
- `crates/ripr/src/lsp/backend/bounded_failure_message_tests.rs::non_git_workspace_warning_keeps_the_remedy_for_short_and_multibyte_roots`
  — the shortest root and a multibyte root keep the remedy inside the bound.
- `crates/ripr/src/lsp/backend/bounded_failure_message_tests.rs::short_analysis_failure_warning_is_unchanged`
  — negative control: a short failure is shown unchanged.
- `crates/ripr/tests/cli_smoke.rs::history_commands_without_a_resolvable_default_base_fail_named`
- `crates/ripr/tests/cli_smoke.rs::first_pr_check_missing_packet_recovers_without_a_resolvable_base`
- `crates/ripr/tests/cli_smoke.rs::first_pr_check_recovery_write_resolves_the_default_base`
- `crates/ripr/src/cli/commands/check_tests.rs::default_base_equal_to_head_is_named_and_distinct_commits_stay_silent`
- `crates/ripr/tests/hostile_repos.rs::default_base_equal_to_head_is_called_out`
- `crates/ripr/tests/hostile_repos.rs::corrupt_packed_refs_without_base_is_not_reported_as_unborn`
- `crates/ripr/tests/hostile_repos.rs::corrupt_loose_refs_without_base_are_not_reported_as_unborn`
- `crates/ripr/tests/hostile_repos.rs::looping_ref_without_base_is_not_reported_as_unborn`
- `crates/ripr/tests/hostile_repos.rs::unreadable_ref_without_base_is_not_reported_as_unborn`
- `crates/ripr/tests/hostile_repos.rs::repository_without_a_usable_base_refuses_with_a_route`
- `crates/ripr/src/cli/parse/tests.rs::base_and_diff_conflict_error_names_the_command_and_both_flags`
- `crates/ripr/tests/configured_base_ref.rs::configured_base_ref_resolves_a_develop_trunk_and_is_disclosed`
- `crates/ripr/tests/configured_base_ref.rs::configured_base_ref_outranks_automatic_resolution`
- `crates/ripr/tests/configured_base_ref.rs::explicit_base_overrides_the_configured_ref`
- `crates/ripr/tests/configured_base_ref.rs::unresolvable_configured_ref_refuses_naming_the_key`
- `crates/ripr/tests/configured_base_ref.rs::every_default_base_consumer_honors_the_key`
- `crates/ripr/tests/configured_base_ref.rs::malformed_base_ref_is_a_config_error_that_does_not_echo_the_value`
- `crates/ripr/tests/configured_base_ref.rs::trunk_without_the_key_has_no_default_base`
- `crates/ripr/tests/configured_base_ref.rs::subdirectory_root_discovers_the_configured_base`
- `crates/ripr/tests/configured_base_ref.rs::symlinked_config_outside_the_repository_is_refused`
- `crates/ripr/tests/configured_base_ref.rs::malformed_config_refuses_the_default_base_instead_of_falling_back`
- `crates/ripr/src/config/schema_parity_tests.rs::analysis_base_ref_parses_and_rejects_non_revisions_without_echo`
- `crates/ripr/src/cli/parse/tests.rs::attached_terminal_stdin_note_fires_only_for_a_terminal`
- `crates/ripr/src/cli/parse/tests.rs::terminal_stdin_disclosure_emits_once_only_for_a_terminal_diff_source`
- `crates/ripr/src/cli/commands/tests.rs::explain_rejects_base_and_diff_together_at_parse_time`
- `crates/ripr/src/cli/commands/tests.rs::explain_keeps_base_and_diff_as_from_artifact_assertions`
- `crates/ripr/src/cli/commands/context_tests.rs::context_rejects_base_and_diff_together_at_parse_time`
- `crates/ripr/src/cli/commands/context_tests.rs::context_keeps_base_and_diff_as_from_artifact_assertions`
- `crates/ripr/tests/cli_smoke.rs::check_diff_stdin_from_a_pipe_stays_silent_about_terminal_disclosure`
- `crates/ripr/tests/cli_smoke.rs::stdin_probe_stalled_child_returns_bounded_timeout`
- `crates/ripr/tests/cli_smoke.rs::stdin_probe_early_exit_returns_write_error`
- `crates/ripr/src/analysis/diff/load/tests.rs::missing_ref_repair_names_the_remote_tracking_form_it_can_resolve`
- `crates/ripr/src/analysis/diff/load/tests.rs::missing_ref_repair_no_remote_arm_names_remote_tracking_refs`
- `crates/ripr/src/analysis/diff/load/tests.rs::missing_ref_repair_tracking_advice_is_not_shadowed_by_a_tag`
- `crates/ripr/src/analysis/diff/load/tests.rs::missing_ref_repair_probes_every_configured_remote`
- `crates/ripr/src/analysis/diff/load/tests.rs::missing_ref_repair_probes_nested_branch_names`
- `crates/ripr/tests/cli_smoke.rs::check_missing_base_advice_names_the_resolvable_remote_tracking_ref`
- `crates/ripr/src/analysis/diff/load/tests.rs::revision_range_repair_names_the_end_the_flag_wants`
- `crates/ripr/src/analysis/diff/load/tests.rs::revision_range_repair_quotes_no_missing_or_unsafe_end`
- `crates/ripr/src/analysis/diff/load/tests.rs::revision_range_repair_leaves_single_revisions_alone`
- `crates/ripr/src/analysis/diff/load/tests.rs::revision_range_separator_is_read_outside_a_commit_message_search`
- `crates/ripr/src/analysis/diff/load/tests.rs::missing_ref_repair_answers_a_range_before_any_remote_or_spelling_advice`
- `crates/ripr/tests/cli_smoke.rs::check_and_diff_answer_a_revision_range_as_a_range_not_a_missing_branch`
- `crates/ripr/src/analysis/diff/load/tests.rs::offline_partial_clone_fetch_is_not_object_damage`
- `crates/ripr/src/git/tests.rs::git_commands_disable_terminal_and_gcm_credential_prompts`
- `crates/ripr/src/git_helper_pin_tests.rs::repository_clean_filter_program_does_not_run`
- `crates/ripr/src/git_helper_pin_tests.rs::clean_filter_planted_after_the_first_call_does_not_run`
- `crates/ripr/src/git_helper_pin_tests.rs::clean_filter_with_an_unspellable_driver_name_is_refused`
- `crates/ripr/src/git_helper_pin_tests.rs::repository_gpg_program_does_not_run_on_log`
- `crates/ripr/src/git_helper_pin_tests.rs::user_scope_filter_definitions_survive_and_repository_ones_are_reset`
- `crates/ripr/src/git_helper_pin_tests.rs::listing_edge_shapes_fail_closed`
- `crates/ripr/src/git_helper_pin_tests.rs::probe_exit_states_fail_closed_when_the_listing_is_unknown`
- `crates/ripr/src/git_helper_pin_tests.rs::trusted_valueless_required_stays_required`
- `crates/ripr/src/git_helper_pin_tests.rs::trusted_valueless_required_filter_still_refuses_raw_content`
- `crates/ripr/src/git_helper_pin_tests.rs::repository_transport_programs_are_reset_and_user_helpers_return_in_order`
- `crates/ripr/src/git_helper_pin_tests.rs::listing_pattern_names_planted_transport_programs`
- `crates/ripr/src/git_helper_pin_tests.rs::listing_free_calls_never_fetch_and_every_call_limits_transports`
- `crates/ripr/tests/cli_smoke/offline_network.rs::planted_promisor_transport_program_does_not_run`
- `crates/ripr/src/git_helper_pin_tests.rs::inherited_git_config_selector_is_removed_from_every_call`
- `crates/ripr/src/git_helper_pin_tests.rs::clean_filter_added_to_an_included_file_does_not_run`
- `crates/ripr/src/git_helper_pin_tests.rs::filter_listing_runs_inside_the_callers_deadline`
- `crates/ripr/src/git_helper_pin_tests.rs::root_probes_and_the_object_session_start_no_filter_listing`
- `crates/ripr/src/git_helper_pin_tests.rs::calls_get_the_options_their_subcommand_needs`
- `crates/ripr/tests/hostile_repos.rs::submodule_repository_helper_does_not_run`
- `crates/ripr/tests/cli_smoke/offline_network.rs::offline_partial_clone_names_the_missing_download_not_object_damage`
- `crates/ripr/tests/cli_smoke/offline_network.rs::everyday_commands_complete_with_the_network_sealed`

## Implementation Mapping

- `crates/ripr/src/analysis/diff/load.rs` resolves an omitted base through
  `resolve_default_base_typed`. Its `default_base_ref_exists` and
  `default_base_probe` helpers preserve a Git timeout as a typed failure.
  A timeout stops the search before any lower-priority candidate.
- `crates/ripr/src/git.rs` owns `run_git_output_with_deadline`, the shared
  Git subprocess boundary used by these probes.
- `crates/ripr/src/cli/parse.rs` (#4319) —
  `attached_terminal_stdin_note` pure decision, the verbatim note const,
  and the single `disclose_attached_terminal_stdin_read` emission site;
  `base_with_diff_conflict_error` parse-time conflict phrasing.
- `crates/ripr/src/cli/commands/check.rs`, `crates/ripr/src/cli/commands.rs`
  (`explain`), `crates/ripr/src/cli/commands/context.rs` (#4319) — one thin
  disclosure call each before dispatching a run that accepted `--diff -`,
  and the parse-time `--base`+`--diff` conflict gate on the fresh path.

## CI Proof

- `RUSTFLAGS="-D warnings" cargo build -p ripr -p xtask` — exit 0 each.
- `cargo test -p ripr -p xtask` — all pass including the four resolution tests.
- `cargo clippy -p ripr -p xtask --all-targets -- -D warnings` clean.
- `cargo fmt --check` clean.
- `cargo xtask check-static-language` pass.
- `cargo xtask check-architecture` pass.
- `cargo xtask check-no-panic-family` pass.
- `cargo xtask check-process-policy` pass.
- `cargo xtask check-doc-artifacts` pass.
- `cargo xtask check-doc-index` pass.
- `cargo xtask check-spec-format` pass.
- `cargo xtask check-traceability` pass.
- `cargo xtask check-output-contracts` pass.
- `cargo xtask check-support-tiers` pass.
- Behavioral repro: `git init` + commit + `refs/remotes/origin/master`
  (no origin/main) → bare `ripr check` resolves `origin/master` (no raw
  error); `git init` + commit, no remote → resolves local `main`; `git
  init` only (no commit) → named actionable message (not raw git error).

## Metrics

- Gate: all four resolution and fail-closed acceptance tests pass.
- Promote to accepted when a new-user onboarding scenario on a
  `master`-default or no-remote repo confirms bare `ripr check` no longer
  surfaces a raw git error.
