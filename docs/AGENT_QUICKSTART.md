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
block below. A Python or TypeScript/JavaScript repo gets test commands
(`pytest` or `unittest`, `jest` or `vitest`) and assertion advice for that
language.

For a preview finding, start with `ripr check --quiet --format agent`. If it
prints a `ripr agent repair --gap-id ...` start, run that exact command.
If the start is absent or refused, use the manual loop for any actionable
finding. Write a focused test, run it, and repeat the check with the same base
and source. Follow the block's STOP rules and any recovery advice in a refusal.
The seam-based `ripr repair` and `--seam-id` routes are Rust only.

A repo with Rust plus another language keeps the Rust block and adds a short
note. The Cursor rule's `globs` and description follow the detected languages.
Detection looks at the root and its immediate children only. A detected language
counts only when `ripr check` enables it (`[languages].enabled` in `ripr.toml`,
or project-marker detection when there is no `ripr.toml`); otherwise the block
says those files are not analyzed and points at `ripr doctor` instead of
promising a loop. `--force` also refreshes the Cursor front matter, but only
when it is exactly the one ripr wrote; your own front matter is kept.

Every language variant uses the same compact post-edit `check --format agent`
report for VERIFY and DONE. The final `verify=` record applies the full-count,
scope and source-currentness checks; preview results remain advisory. No
variant requires a full JSON report for ordinary completion.

## What `--agents` does to your files

- It writes a short block (about 4.6 KB, roughly 1,150 tokens) between `<!-- ripr:agents:begin ... -->`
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

This is the exact text `ripr init --agents` writes. It is also the whole
loop, so you can paste it by hand into any agent instruction file.

```markdown
## ripr: static test-gap finder (Rust). Run it after you change behavior.
ripr reads your diff and says which changed lines no test appears to check. It never runs
tests or mutants; "exposed" is static evidence only. It does not edit files.

Before you start: save the source change; steps 1-5 read it uncommitted. Commit it only for guided repair.
Only edit tests; never change production code to make a gap go away. Resolve the intended base
to a commit once (`git rev-parse <branch>`) and pass `--worktree` with that fixed `--base <sha>`
to every check; untracked files are invisible until `git add -N PATH`; `/target/` in .gitignore. Run `cargo test` on the change first: a test that fails already notices it, so STOP and report that instead of writing one.

Loop (max 3 rounds per gap):
1. FIND    `ripr check --quiet --format agent --worktree --base <sha>`.
           Read gap, test and next lines. Exit 0 can still mean gaps; 2/3 = stop (read stderr).
           `unconfirmed_gaps=` rows are gaps too (advisory). `unanalyzed=`: `git add -N` a file only if your change needs it. Never force-add ignored generated files.
2. DETAIL  Gap rows only, whatever `next=` names. Skip when `missing=` is one code value (`missing=total == 100`): not `-`, a sentence, `…` or `(+N more)`.
           Otherwise follow the printed `ripr explain ...` with its selector and scope. Add `--format agent`
           only if no `--format` is present; for `--from` plus `--suppression-policy`, keep it as printed.
           Under `open=`, follow a printed `next=ripr context ...` as-is (JSON); skip it after `done=` or `stop=`. Optional: `ripr agent stub --at FILE:LINE --kind KIND [--write]`.
3. WRITE   One focused test next to the related test, pinning what the change is meant to do (from the task or the diff's purpose,
           not copied from a run): assert_eq! on exact values for every changed field, branch and boundary (below, equal, above). Not `.is_some()`, `.is_empty()`, `<=`, or only whole-struct equality.
4. VERIFY  `cargo test <your_test_name>` must pass; run the full `cargo test` once too. If the code returns a value the change
           does not intend, or another test fails, STOP and report it (the change may be unintended; do not pin it).
           Then run `ripr check --quiet --format agent` once more with the same root, `--base` and `--worktree` on the saved source
           (new files need `git add -N PATH`); check its exit status before reading it, and change no inputs before DONE.
5. DONE    Use that same report; require exit 0 and its last line `verify=complete|...` or
           `verify=complete_with_limits|...` (only analyzer limits remain; report its `limits=`).
           `verify=refused` with gap rows (`gaps=` or `unconfirmed_gaps=` above 0): return to FIND while a gap is neither tested nor already noticed by a test (none left: as below); if inputs change, repeat VERIFY before DONE.
           `verify=refused` with no gap row left: make the LIMITS pass below once, then STOP; a missing `verify=` line or a cut-off report means STOP; `done=` or an empty gap list alone is never enough.
           Report tests and static result; this does not establish runtime bug detection.

STOP and report instead of looping when:
- the outcome names empty scope, no changed behavior, partial analysis, unsupported input or failed analysis;
- verify is refused with no gap row left: only `limits=` remain, lines ripr could not judge (not a clean result). Make one LIMITS pass over the other rows and the `+N more` lines: would an existing test fail
  if the line were wrong? Read the tests, or break the line in a throwaway copy. Where none would, add one exact test (step 3; at most 5 in all) and run it. Then report the tests, any line left, `limits=` and `stop=` as unproven;
- an existing test already fails when a gap's line is broken in a throwaway copy (write nothing for that gap; name the test); the same gap remains after 3 exact-assert tests (maybe an equivalent change, e.g. `>` vs `>=` with equal results); or `ripr check` exits 2 or 3.

Optional guided repair (Rust seams ripr can bind to one test file; commit the production change first, as above — tests stay editable):
  `ripr repair <seam-id-or-probe-id> --root .` -> edit only the named test file -> `ripr continue`
  If it refuses (exit 2 or 3), fall back to steps 3-5. `ripr status --root .` resumes an attempt.

Do not read target/ripr/pilot/*.json (2-4 MB). MCP is optional and read-only; the CLI above is cheaper. Setup: ripr init --mcp (Codex: --agents codex --mcp)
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

The CLI loop avoids the MCP startup cost. Fetching the default MCP tool list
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

**Done** requires the focused test to pass and the successful post-edit
`ripr check --quiet --format agent` for the same root, base and saved source
used by the loop. Use that single report for both verification and the done
decision; if inputs change, run the check again. Read its last line, not just
`done=`, an empty gap list or the human messages `State: no test gap found`
and `State: no gap selected for repair`. That `verify=` record is projected
from the producer's outcome and full summary counts, never from the displayed
subset:

- `verify=complete|outcome=O|findings=N|exposed=N` means the outcome is
  `complete_no_findings` or `complete_with_findings`, the full
  `findings` and `exposed` counts are equal, and no unanalyzed working tree,
  untracked source in an enabled language excluded from the diff, partial or
  no-scope condition applies. A new file stays untracked until
  `git add -N <path>`, so stage new files before the post-edit check.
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
  asks for one test of the changed line, with `verify=refused`; write that
  test and run VERIFY again. A changed line another finding already reads
  `exposed` on needs no added test.
  The loop may end in DONE; report the `limits=` as unproven, not as
  exposed. Any gap, `no_static_path`, weak or smoke-only related test, test
  without an exact assertion, preview finding or suppressed unexposed
  finding keeps `verify=refused`.
- `verify=refused|...|reason=R,...` names every unmet condition
  (`outcome_missing`, `no_behavior_in_scope`, `analysis_incomplete`,
  `unexposed_findings_remain`, `unanalyzed_working_tree`, `untracked_source_excluded`,
  `partial_scope`, `no_scope`).
  `no_scope`, `no_changed_lines` and `no_behavioral_candidates` are complete
  analyses of an empty scope; they do not establish completion of the
  requested behavior review.
- The record is the last line, after the bounded gap lines, so a truncated
  report cannot leave a leading success marker. A missing `verify=` line means
  STOP.

The full JSON (`--format json`) remains an explicit drilldown, not ordinary
model input. Test execution stays a separate proof (`cargo test`).

**Stop and report** the actual state when the outcome is empty, partial,
unsupported or failed, required evidence is missing, or output is truncated.
For an empty scope, confirm the intended base and saved source, then rerun
with the appropriate `--base` or `--worktree` option; do not interpret zero
findings as an all-clear. For truncation, follow the report's output-budget
recovery and inspect a complete report. Check the command's own exit status
before reading its JSON so a successful downstream filter cannot hide a failed
check.

After the one LIMITS pass, an analyzer limit means stop and report. So do three exact-assertion tests that leave the same gap (often
an equivalent change such as `>` versus `>=` where both branches return the
same value) and exit code 2 or 3. None of them means
change production code until the gap disappears. A completed static loop
still does not establish that tests catch real bugs.

## More

- [Quickstart: agent repair details](QUICKSTART.md#agent-repair-details)
- [Exit codes](EXIT_CODES.md)
- [LLM operator guide](LLM_OPERATOR_GUIDE.md) (the artifact-level workflow; large)
- `AGENTS.md` at the repository root is for people developing `ripr` itself, not
  for projects that use it.
