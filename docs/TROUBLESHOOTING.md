# Troubleshooting

Use this page when `ripr` reports nothing, stops, or reports something you did
not expect, and the screen alone does not tell you why.

Every line in a `text` block below is text `ripr` prints: a whole output line,
or the stable part of a longer one that also carries your paths and names. A
test (`crates/ripr/tests/troubleshooting_guide.rs`) reproduces each situation
with the built binary and fails when quoted text stops appearing, so this
page cannot drift from the product.

## Read these three things first

Most surprises are explained by three parts of the `ripr check` screen.

1. **`base:` and `head:`** near the top say what was compared. A wrong base
   or an unexpected `head: HEAD` (committed history only) explains most empty
   results.
2. **`Analysis outcome:`** says whether the analysis was complete and why the
   result is what it is. Its `Counts:` line gives the size of the diff ripr
   read. It adds candidate lines (changed lines ripr considers) when the
   `Summary:` line above does not already account for them.
3. **The exit code.** `0` means the command completed, with or without
   findings. `2` means it could not complete. `3` means ripr declined or a
   gate blocked. See [Exit codes](EXIT_CODES.md).

If the setup itself is in doubt, run `ripr doctor`. Lines marked `!` are
failures and each one carries a `Fix:` line.

## ripr reports nothing

An empty result is never proof that the change is well tested. Find the line
that matches your screen.

### The diff is empty

```text
Nothing to check: the diff against the comparison base is empty (no changed files), so ripr examined no behavior.
Safe next action: you are on `main`, which is the comparison base; edit a tracked source file or switch to a feature branch
```

`ripr` compares your work against a base branch. On the base branch itself
with a clean tree there is nothing to compare. A plain `ripr check` in the
default human format analyzes the last commit instead (`--base HEAD~1`) and
says so on stderr; this message appears for a first commit with no parent.
With `--base <base branch>` on a commit that has a parent, the line instead
suggests `ripr check --base HEAD~1`.

- Edit a tracked file, or switch to your feature branch.
- To look at work that is already committed on the base branch, pass the
  commit before it: `ripr check --base <commit before the change>`.

### A new file is not picked up

```text
untracked: 1 file not analyzed (src/new.rs)
Safe next action: run `git add -N <paths>` for the new files, then `ripr check --worktree` to include them and any staged or unstaged tracked edits, or pass `--diff PATH`
```

Untracked files are not part of any Git diff, so `ripr` cannot see them. The
`untracked:` line names the files. Run `git add -N <path>` (intent to add) or
`git add <path>`, then run `ripr check --worktree`. A new Rust file must also be
declared (for example `mod new_module;`) from a module its crate compiles;
until then `ripr` reports it as not analyzed because no `mod`, `#[path]` or
`include!` reaches it.

### Only comments or tests changed

```text
Analysis outcome: no changed line is behavior ripr checks (analysis complete)
No findings: ripr checked no changed behavior.
```

The diff has changed lines, and none of them is production behavior that
`ripr` checks. Comment edits, whitespace and changes that touch only test code
produce no finding. This is the expected result for a test-only commit.

If you expected a finding, the base probably already contains your production
change. This happens when you commit the code, then the tests, and compare
against the commit in between. Choose a base before the production change:
`ripr check --base <commit before the change>`.

### Only documentation or configuration changed

```text
Nothing to check: no changed source file in a language ripr analyzes was available, so ripr examined no behavior.
```

Files were changed, and none is source code in a language `ripr` reads. No
action is needed.

### The changed language is in preview and not enabled

```text
The Python adapter is preview and not enabled, so these files were not analyzed
To enable, append "python" to the existing `languages.enabled` array in the configuration listed above.
```

Python and TypeScript are previews. Without a `[languages] enabled` list in
`ripr.toml` (or with no `ripr.toml` at all), ripr enables them from project
markers or source under `src/` or `tests/` (Python also reads `test/`); once that list is set, it decides. When
no list is set, the note names the project files and directories ripr looked for at the
root and did not find. The note also prints the exact `ripr.toml` edit for your repository: the adapters to append when an explicit list exists, as here, or a
`[languages]` block to add when it does not. Apply it and run `ripr check`
again. Results from a preview language are advisory. See
[language configuration](CONFIGURATION.md#languages).

### Rust is switched off in `ripr.toml`

```text
Not analyzed: 1 changed file(s) in a language ripr is not set up to analyze.
Fix: The effective [languages].enabled set is ["python"], which excludes rust; add "rust" to [languages].enabled in ripr.toml and re-run the analysis.
```

A `[languages]` list replaces the defaults, so a list that names only a
preview language turns Rust off. Add `"rust"` to the list.

### The changed language is not supported

```text
ripr analyzes Rust, plus TypeScript/JavaScript and Python as previews; review these changes with their own tests.
```

The same line names the files that were left out. `ripr` has nothing to say
about them, so the analysis is reported as incomplete.

### Findings exist but are withheld

```text
Withheld by owner opt-out (owner_mutants_skip): 1 finding(s); the changed owner or a scope enclosing it carries `#[mutants::skip]`, so ripr does not list it as a gap. Remove the attribute to see these findings.
```

`ripr` honors `#[mutants::skip]` on a changed function and on an enclosing
`impl`, `trait`, inline module or file. The summary line also
counts findings hidden by a suppression file as `suppressed by your settings`.
Remove the attribute or the suppression entry to see them again. See
[Coming from cargo-mutants](FROM_CARGO_MUTANTS.md).

### Every finding reads `exposed`

```text
Static exposure: exposed
```

This is the good result: a related test appears to notice the change. `ripr`
still lists the finding so you can see which test it matched. It is static
evidence, not a test run.

## ripr stops with an error

### There is no default base

```text
could not resolve a default base (no origin/main, origin/master, or local main/master found)
```

Exit code `2`. Without `--base`, `ripr check` looks for `origin`'s default
branch, then `origin/main`, `origin/master` and a local `main` or `master`;
this repository has none of them, for example because its trunk has another
name. Pass `--base <ref>`, or set `base_ref` under `[analysis]` in `ripr.toml`.
`ripr doctor` still exits `0` here and, once the repository has a commit,
prints a recommended first command you can run as is.

### The base does not resolve

```text
does not resolve to a commit (the analysis did not run)
```

Exit code `2`. The message names the ref. Check its spelling with
`git branch --list`, fetch it, or pass `--base <ref>` for a ref the
repository has.

With a resolved default base, doctor reports `git_base` and names the ref.
A shared ancestor with HEAD passes. If none is available, a shallow clone gets
the `git fetch --unshallow` and Actions `fetch-depth: 0` repairs. For unrelated
histories in a full clone, choose a `--base` on HEAD's history. These advisories
keep exit 0 when other checks pass. For an origin without a default-branch
pointer, doctor suggests `git remote set-head origin --auto`. Doctor leaves
fetching and ref changes to the user.

In CI the usual cause is a shallow clone. A `--depth` clone also tracks only
the branch it cloned, so ripr asks you to widen `origin` before fetching:

```text
This is a shallow clone that tracks a single branch: widen it with `git remote set-branches origin "*"`, then fetch the missing history with `git fetch --unshallow origin`
```

In GitHub Actions, set `fetch-depth: 0` on actions/checkout instead.

When the name is close to a branch or tag that exists (for example
`--base mian`), the message leads with `No ref named ... exists here` and a
did-you-mean. Otherwise, with no remote, it asks you to check the spelling and
add a remote if the ref lives elsewhere; with a remote, it suggests fetching,
after which a branch is named `<remote>/<name>` (usually `origin/<name>`).
Check the name against `git branch --all` before fetching. In a shallow clone, the widening follows only as the repair
for a branch that does live on origin, printed as `git -C <root> ...` when `--root`
selects another directory. The fetch creates the remote-tracking ref, not a
local branch, so rerun with `--base origin/<name>` as the advice says.

### A partial clone has no network

```text
This is a partial clone (for example `--filter=blob:none`): the file contents for this range were never downloaded
```

Exit code `2`. ripr makes no network requests and runs fully offline, but a
blob-filtered clone stores only the files it checked out. To diff against an
older base, Git downloads the missing contents from the clone's remote on
demand, and here it could not: the remote was unreachable, refused access, or
no longer has them. Re-run where Git can reach that remote, or
analyze a full clone (in GitHub Actions, remove `filter:` from
actions/checkout). ripr's Git calls never prompt on the terminal or open a
Git Credential Manager window, so an unreachable or unauthenticated remote
fails at once (a `GIT_ASKPASS` helper you configured still runs). Only the
`https`, `http` and `ssh` transports may fetch during ripr's Git calls, so a
clone whose promisor remote is a local `file://` path gets this message too:
analyze a full clone instead.

### The directory is not a Git repository

```text
This root is not inside a Git work tree (the analysis did not run).
```

Exit code `2`. `ripr check` needs Git history to find the change. Run it
inside the repository or pass `--root <path>`. Without Git, `ripr pilot
--root .` inspects the workspace as it is, and `ripr check --diff <file>`
reads a patch you supply.

### The root does not exist

```text
is not a directory; pass the directory that contains the workspace
```

Exit code `2` from `ripr check`. `ripr doctor` reports the same problem as a
failed check, with exit code `3`:

```text
! root directory does not exist at
Fix: create the directory or pass an existing path with `--root`
```

### The root is a subdirectory of the crate

```text
has no Cargo.toml of its own, so the path-dependency graph is unavailable: code and tests outside this directory were not analyzed
```

The command still exits `0`; the screen reads
`limitations below (analysis incomplete)`.

`--root` must point at the directory that holds `Cargo.toml`, not at `src`.
The same message ends with the `ripr check --root` command to run instead.
When you run `ripr` without `--root` from inside a crate, it finds the
nearest `Cargo.toml` on its own.

### `ripr.toml` is rejected

```text
invalid ripr.toml
Fix the error above in ripr.toml and rerun
```

Exit code `2`. The message quotes the line and names the allowed keys.
Configuration is optional, but an invalid file is never ignored. Run
`ripr config validate` after editing. See [Configuration](CONFIGURATION.md).

### A supplied diff names files that are not in the tree

```text
a changed file is absent from the working tree during language analysis
```

`ripr check --diff <file>` reads the patch against the files under the root.
If the patch was made in another directory or with a path prefix, its paths
do not match. The command still exits `0`; the screen reads
`limitations below (analysis incomplete)`. Create the patch from the repository
root, or pass the matching `--root`.

## A finding looks wrong

`ripr` reads code; it does not run tests. Its findings are static evidence
and can be wrong in both directions. See [Static limits](STATIC_LIMITS.md) for
what the analysis cannot see.

### "no path" although a test covers the code

```text
Why no path: no related test was found that reaches this change
this is not a coverage assessment
```

`ripr` found no test that it can connect to the changed function by reading
the code. Tests that reach the code through macros, helper-call chains,
integration tests the static model does not trace, or another language are
the usual causes. If such a test
exists, the finding is a limit of the analysis, not a gap in your tests. If
none exists, add a test next to the code.

When `ripr` did find a test entry that may lead to the change but could not
trace the calls in between, it says so instead:

```text
Why no path: a test may reach this change through a call path ripr does not trace; this does not show that the tests miss it
```

The Summary then counts it as `1 no test path (1 through a call path ripr
could not trace)`, and the `Next step` names the test and entry to inspect.

### "weak" although the test has assertions

```text
Why weak: a related test reaches this change, but no assertion tells the old and new behavior apart
```

The related test runs the changed code, and its assertions would pass with
both the old and the new behavior. The `Missing check:` line names the input
or value that would tell them apart. `ripr explain` shows the evidence for one
finding and `ripr context --at` shows the code and test around it. Pass the
finding id (`probe:...`) that `ripr check` prints, or the `file:line` when
only one finding is on that line: a changed comparison that is also the
function's return value has two findings on one line, and the error then lists
both ids to choose from.

### `explain` says no finding matched

`ripr explain` and `ripr context` select a finding by its id or by the
`file:line` that `ripr check` printed. When a location matches nothing, the
command stops with exit code `2` and the message ends with the cause:

```text
No finding is at line
is not the path of a file from the analyzed root
exists, but this run has no finding anywhere in it
```

- The first names the lines in that file that do have a finding. Retry with
  one of them.
- The second means the text is not a file path from the analyzed root. Give
  the path from that root (`src/lib.rs:12`; a unique trailing part such as
  `lib.rs:12` also works), check the spelling, or pass `--root`.
- The third means the file exists and this run reported nothing in it. The
  next sentence says which reason applies to the line you named: a pattern in
  `ripr.toml` (`generated_file_patterns` or `excluded_file_patterns`) left
  the file out, so it was not analyzed (removing or narrowing the pattern
  lifts that exclusion, though a built-in generated-file rule can still
  apply); the
  diff changes no text line of the file; the line is not one the diff changed
  (the changed lines are listed); or the line changed and has no finding, as
  a comment or test code does. When the analysis was incomplete, the message
  says so instead, because the file may not have been analyzed at all.

## A printed command does not run

### `python: command not found` from a Python verify command

A verify command that uses Python on PATH starts with `python -m pytest`
or `python -m unittest`. On a host that has `python3` but
no `python` on `PATH` (a plain Debian, Ubuntu or macOS shell outside a virtual
environment), the shell stops with `python: command not found`.

- If the project has a virtual environment, activate it and run the command
  again: an active environment provides `python`. When the environment is a
  `.venv` or `venv` directory at the project root, `ripr check` on Linux and
  macOS can print the pytest command with `.venv/bin/python` or
  `venv/bin/python`, which needs no activation.
- Otherwise run the same command once with `python3` in place of `python`.
- Run `ripr doctor --root <project-dir>` to check the pytest runtime. Use the
  verify command's working directory here, including for a nested project.
  The pytest line reports the project environment or the PATH `python -m pytest`
  probe for that directory.

RIPR spells the PATH interpreter `python` on every host, including Windows.
Your shell resolves that name when you run the suggested command. The confidence
printed beside the command says how sure `ripr` is that it names the right
test from the right directory; it does not say the interpreter is installed.

## The editor shows nothing

Run `ripr: Show Status` in VS Code, save the file and use the refresh action.
The editor reads saved files, so an unsaved edit has no diagnostics yet, and
the causes on this page apply there too. See
[Editor extension](EDITOR_EXTENSION.md) and
[Server provisioning](SERVER_PROVISIONING.md).

## Still stuck

Open a [first run report](https://github.com/EffortlessMetrics/ripr-swarm/issues/new?template=first_run_report.yml)
or a [wrong finding report](https://github.com/EffortlessMetrics/ripr-swarm/issues/new?template=wrong_verdict.yml)
and include the output of `ripr --version`, `ripr doctor` and a verbose log.

### Attach a verbose log

Add `-v` (or `--verbose`) anywhere on the command line that surprised you and
save stderr:

```bash
ripr -v check 2> ripr-debug.log
```

When you cannot edit the command (the editor extension, an MCP host, a Git
hook or CI), set `RIPR_VERBOSE=1` in its environment instead. The variable
adds stderr lines only: stdout, JSON, SARIF and the exit code stay as they
are. The `-v` flag itself also widens a few screens on stdout (`ripr doctor`,
`ripr agent card`, `ripr agent status`, the file-cache fields of
`ripr check --format json`) and writes the `ripr pilot` timings file,
so use the variable when another tool reads stdout.

```text
ripr: verbose mode enabled
ripr: analyzing 1 language(s): rust (default)
ripr: mode = draft; scope = worktree
```

The first line is printed for `-v` only; `RIPR_VERBOSE=1` starts at the
second.

For a one-line boundary change the diagnostic lines look like this (the
`ripr progress:` lines in between are left out; the timings and paths are
your own):

```console
ripr: verbose mode enabled
ripr: analyzing 1 language(s): rust (default)
ripr: mode = draft; scope = worktree
ripr: timing [worktree] loading_input took 0 ms
ripr: analysis complete — 1 probe, 1 finding
ripr: timing [worktree] analyzing took 74 ms
ripr: verdict ./src/lib.rs:2 weakly_exposed [reach=yes infect=weak propagate=yes observe=yes discriminate=yes]; first stage short of yes: infect: Related tests contain input values, but the equality-boundary check is missing
ripr: timing [worktree] building_output took 0 ms
ripr: timing [worktree] completed after 74 ms total
```

When the run reads or stores Rust file facts, a
`ripr: rust file facts: <N> reused, <N> recomputed, <N> stored` line follows
the `analysis complete` line. The log names the analyzed languages, each with why it is in the run
(`default` for Rust without a `[languages] enabled` list, `detected` for
Python or TypeScript found by project markers, `set in ripr.toml` for an
explicit list, `Perl facts` for a supplied Perl packet or producer), the mode and diff scope, how long each phase
took, and one `ripr: verdict` line per reported finding (at most 50) with its
class, the five stage states and the first stage that is not `yes`, with the
reason ripr recorded for it. The log carries file paths and short source excerpts
from your repository; read it before attaching it to a public issue.
These diagnostics cost nothing when they are off: a default run neither
formats nor prints these lines.
