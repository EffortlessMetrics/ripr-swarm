# Agent quickstart

Wire `ripr` into a coding agent in one step. `ripr` is a static test-gap finder:
it reads your diff and names the changed behavior no current test appears to check.
It never runs tests or mutants, never edits files, and its answers are static
evidence, not proof that tests catch real bugs.

For Muse, follow the [native plugin guide](../plugins/muse/ripr/README.md)
for installation, MCP approval, and the `ripr-setup` and `ripr-repair` skills.
The commands below generate instruction files for Claude Code, Codex, and Cursor.

```bash
ripr init --agents claude    # CLAUDE.md             (Claude Code)
ripr init --agents codex     # AGENTS.md             (Codex and other AGENTS.md readers)
ripr init --agents cursor    # .cursor/rules/ripr.mdc (Cursor)
ripr init --agents all       # all three
```

Add `--dry-run` first to see exactly what would be written. Then commit the file
so every session sees it.

## Python and TypeScript repos

`--agents` looks at the repo root for `Cargo.toml`, `pyproject.toml` / `setup.py`
/ `pytest.ini`, and `package.json` / `tsconfig.json`. A Rust repo gets the Rust
block below. Every repo gets the same steps; a Python or TypeScript/JavaScript
repo gets its own test commands (`pytest` or `unittest`, `jest` or `vitest`) and
assertion advice.

Preview results are advisory. If the report prints a `ripr agent repair
--gap-id ...` start, you may run that exact command; otherwise work by hand. The
seam-based `ripr repair` and `--seam-id` routes are Rust only.

A repo with Rust plus another language gets one block that names the test commands
of each. The Cursor rule's `globs` and description follow the detected languages.
Detection looks at the root and its immediate children only. A detected language
counts only when `ripr check` enables it (`[languages].enabled` in `ripr.toml`,
or project-marker detection when there is no `ripr.toml`); otherwise the block
says those files are not analyzed and points at `ripr doctor` instead of
promising results. `--force` also refreshes the Cursor front matter, but only
when it is exactly the one ripr wrote; your own front matter is kept.

The block asks for one `ripr check` and never for a second. In 60 recorded runs
on real pull requests, agents told to repeat the check until it read
`verify=complete` always ended on `verify=refused`, took longer (a median of 215
and 275 seconds in two versions, against 124 without ripr), and wrote no better
tests. In a smaller test, agents that broke the changed lines
themselves seemed to do better, with or without ripr's report. The numbers and
their limits are in the [agent evaluation](AGENT_AB_EVAL.md).
Read ripr's report as a list of places to look; it is not evidence that an
agent's tests are good enough.

## What `--agents` does to your files

- It writes a short block (about 3 KB, roughly 650 tokens) between `<!-- ripr:agents:begin ... -->`
  and `<!-- ripr:agents:end -->` markers.
- A missing file is created. An existing file keeps all of your content; the
  section is appended after it.
- A rerun changes nothing. If you edited text inside the markers, a plain rerun
  keeps your edit; `--force` replaces only the marked section with the current
  text.
- A symlinked file, a file that is not valid UTF-8 text, or a start marker with
  no end marker is refused and nothing is written.
- `--agents` on its own does not create `ripr.toml`, so `ripr check` keeps its
  built-in defaults; run plain `ripr init` when you want a policy file. With
  `--ci` or `--mcp`, a missing `ripr.toml` is created. An existing one is
  always kept.

## The block

This is the exact text `ripr init --agents` writes. It holds every
step, so you can paste it by hand into any agent instruction file.

```markdown
## ripr: static test-gap finder (Rust). Run it once after you change behavior.
ripr reads your diff and names changed lines whose tests it could not confirm. It never edits files and never
runs tests or mutants, so its report is a list of places to look, not a result.
Only edit tests; never change production code to clear a line.

1. LOOK   Save the change and run the existing tests on it first: a test that fails already notices it, so STOP and report that.
          Then run `ripr check --quiet --format agent --worktree --base <sha>` once. `<sha>` is the commit
          your change starts from (`git merge-base HEAD <default-branch>`); run `git add -N PATH` first for a new source file,
          never for ignored generated files. `verify=refused` is normal here, and `verify=complete` does not mean the tests are enough.
          Do not run it again to clear its lines. No lines, a `stop=` line, or exit 2 or 3 (read stderr): go on without it and say so.
2. LIST   From the diff and those lines, list what the change is meant to do: each new branch, boundary, early exit, removed guard, error and return value.
3. BREAK  In a throwaway copy, make one small plausible mistake at a time in the changed code (shift a boundary, drop a condition,
          a call or an early exit, swap a value) and run the nearest tests with `cargo test <name>`. Undo it before the next one.
4. WRITE  When every test still passes and the behavior really changed, that break is a gap. Write one focused test next to the related test,
          with exact expected values worked out from what the change is meant to do, not copied from a run. Rust: `assert_eq!`, not `.is_some()` or `.is_empty()`.
          It must fail on the break and pass on the real code. Write nothing for a break that a test already notices.
          If the real code returns a value the change does not intend, or another test fails, STOP and report it; do not pin it.
5. DONE   Stop when each behavior on the list has a break that a test notices or a reason why none can, and run the whole suite once. Report the tests you added,
          any break you left alone with the reason, and that ripr's part is static evidence that does not establish runtime bug detection.

Optional guided repair of one Rust gap: commit the production change, `ripr repair <seam-id-or-probe-id> --root .` with an id the report prints, edit only the named test file, then `ripr continue`. If it refuses, go on by hand.
Do not read target/ripr/pilot/*.json (2-4 MB).
MCP is optional and read-only; the CLI above is cheaper. Setup: ripr init --mcp (Codex: --agents codex --mcp)
```

## Optional: register the MCP server

The MCP server exposes a bounded, read-only evidence workflow. For a known
workspace start with `ripr_refresh`, then use `ripr_list_gaps` and
`ripr_get_gap` to inspect one selected item; `ripr_workspace_status` is for
diagnosis and polling an in-flight refresh, not a prerequisite. `ripr_prepare_repair` prepares an
eligible item's in-memory transaction or reports the typed limitation. It does
not edit source or tests, run verification, or create a durable CLI attempt.
See the [progressive MCP flow](interop/mcp.md#progressive-flow) for repair
cards, attempt and receipt inspection, and snapshot-pinned reads.

Refresh explicitly after edits. Like `ripr check`, `ripr_refresh` reads saved
tracked edits when any exist; pass `source: "committed"` or
`source: "worktree"` to force one, and repeat any explicit `base` on each
refresh. The server does not watch the worktree.

The CLI avoids the MCP startup cost. Fetching the default MCP tool list
adds about 12 KB to a session.

Register the server if your agent prefers tools. `ripr` must be on `PATH`, or
run through `npx` (see below).

| Agent | Register |
| --- | --- |
| Claude Code | `ripr init --mcp` writes `.mcp.json` (keeps your other servers), or `claude mcp add --scope project ripr -- ripr mcp --stdio`. Claude Code asks you to approve the project server. |
| Codex | `ripr init --agents codex --mcp` writes `.codex/config.toml` and, like every `--mcp`, `.mcp.json` (both keep your other settings); Codex loads it once you trust the project. Or `codex mcp add ripr -- ripr mcp --stdio` for every project (user-global config). |
| Cursor | `ripr init --agents cursor --mcp` writes `.cursor/mcp.json` (keeps your other servers), or add the entry below by hand. |

Cursor and Claude Code share one entry shape:

```json
{
  "mcpServers": {
    "ripr": {
      "command": "ripr",
      "args": ["mcp", "--stdio"],
      "env": { "RIPR_MCP_TOOLS_LIST": "slim" }
    }
  }
}
```

If ripr is a project npm dev dependency rather than on `PATH`, set
`"command": "npx"` and `"args": ["--no-install", "ripr", "mcp", "--stdio"]`
instead; `ripr init --mcp` always writes `"command": "ripr"`.

The slim `tools/list` is the default, and the `env` line keeps older ripr builds slim too (results are unchanged). If your host validates results against `outputSchema`, set the value to `full`.

`ripr init --mcp` and the Cursor file were exercised against the real
`ripr` binary. The `claude`, `codex` and Cursor clients' own registration and
approval steps were not run here; treat those lines as configuration, not a
support claim. Full MCP details:
[MCP evidence and repair preparation](interop/mcp.md).

## Choosing between `explain` and `context`

For one finding, pick by what the consumer is:

| Need | Command | Output |
|---|---|---|
| A model reading a few lines under a token budget | `ripr explain <id> --format agent` | compact lines with an explicit `done=` / `open=` / `stop=` terminal line, `owner=` / `before=` lines, and a `next=` context command only when the packet holds more |
| A person reading why it was flagged | `ripr explain <id>` | human explanation |
| A tool or agent that needs fields (related tests, seams, evidence) | `ripr context --at <id>` | JSON packet (always JSON) |

`explain --format agent` is a static advisory projection, not a runtime result.
`explain --format json` is refused; use `ripr context`.

## When the agent should stop

The agent is done when each behavior the change is meant to have has a break
that some test notices, or a stated reason why none can, and the test suite passes. Running those tests is the
evidence. ripr's report is not a finish line, and the block says not to repeat
the check to clear it.

The report still ends in a `verify=` record, for a person or a tool that wants to
know how much of the diff ripr could confirm. It is projected from the producer's
outcome and full summary counts, never from the displayed subset. Read it rather
than `done=`, an empty gap list or the human messages `State: no test gap found`
and `State: no gap selected for repair`:

- `verify=complete|outcome=O|findings=N|exposed=N` means the outcome is
  `complete_no_findings` or `complete_with_findings`, the full
  `findings` and `exposed` counts are equal, and no unanalyzed working tree,
  untracked source in an enabled language excluded from the diff, partial or
  no-scope condition applies. A new file stays untracked until
  `git add -N <path>`, so stage new files before the check.
  Gitignored source is named in the notes but does not refuse.
- `verify=complete_with_limits|outcome=O|findings=N|exposed=E|limits=CLASS:COUNT,...`
  (#14821) means every condition above holds except equal counts, and every
  unexposed finding is an analyzer limit no test edit can close: a
  candidate-current, non-preview `static_unknown`, `infection_unknown` or
  `propagation_unknown` finding that a test calls and that some exact test
  pins: a related test reaches it and is `strong`/`medium` there, or is a
  test ripr reads as `strong`/`medium` on another finding of the same
  changed function in this run.
  No related test bound to it may assert only weakly (`weak` or `smoke`).
  That exact test must be one this diff adds (#20302): its first line is an
  added line. Exact tests that were there before the change leave the
  finding listed as an `unconfirmed_gaps=` row under an `open=` line that
  asks for one test of the changed line, with `verify=refused`. A changed line another finding already reads
  `exposed` on needs no added test.
  Report the `limits=` as unproven, not as exposed. Any gap, `no_static_path`, weak or smoke-only related test, test
  without an exact assertion, preview finding or suppressed unexposed
  finding keeps `verify=refused`.
- `verify=refused|...|reason=R,...` is the usual result on a real pull request. It
  names every unmet condition
  (`outcome_missing`, `no_behavior_in_scope`, `analysis_incomplete`,
  `unexposed_findings_remain`, `unanalyzed_working_tree`, `untracked_source_excluded`,
  `partial_scope`, `no_scope`).
  `no_scope`, `no_changed_lines` and `no_behavioral_candidates` are complete
  analyses of an empty scope; they do not establish completion of the
  requested behavior review.
- The record is the last line, after the bounded gap lines, so a truncated
  report cannot leave a leading success marker. A missing `verify=` line means the
  report is incomplete.

The full JSON (`--format json`) remains an explicit drilldown, not ordinary
model input. Test execution stays a separate proof (`cargo test`).

**Stop and report** when the changed code returns a value the change does not
intend, or a test other than the new one fails. Do not change production code to
make a listed line go away.

When the report is empty, partial, unsupported or failed, or exits 2 or 3, say so
and go on without it. For an empty scope, check the base commit and that the change
is saved, with new files recorded by `git add -N`. Zero findings are not an
all-clear, and nothing in the report establishes that tests catch real bugs.

## More

- [Quickstart: agent repair details](QUICKSTART.md#agent-repair-details)
- [Exit codes](EXIT_CODES.md)
- [LLM operator guide](LLM_OPERATOR_GUIDE.md) (the artifact-level workflow; large)
- `AGENTS.md` at the repository root is for people developing `ripr` itself, not
  for projects that use it.
