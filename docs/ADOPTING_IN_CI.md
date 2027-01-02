# Adopting RIPR In CI

This is the short, ordered path for a team adding RIPR to GitHub CI for the
first time. Each step links to the page that owns the detail; this page does not
restate their contracts.

```text
1. generate the workflow          (advisory, never fails the job)
2. visible-only                   (runs the gate, still never blocks)
3. create a reviewed baseline     (its own PR)
4. baseline-check                 (blocks only new policy-eligible gaps)
```

All findings use static vocabulary. A baseline checkpoints reviewed static
findings; it is not a suppression and not runtime mutation evidence.

## Quickest start: the Action

For an advisory check before adopting the generated workflow, two steps are
enough. A complete workflow file, for example `.github/workflows/ripr.yml`:

```yaml
name: ripr
on: pull_request
permissions:
  contents: read
jobs:
  ripr:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v6
      - uses: EffortlessMetrics/ripr/.github/actions/ripr-check@<release tag or commit SHA>
```

Replace the placeholder with the tag of ripr 0.11.0 or later (`v0.11.0`), or
a commit SHA; earlier release tags do not contain the Action. A commit SHA
installs the release that the Action's `version` input defaults to at that
commit, which can be older than the commit itself; set `with: { version: ... }`
to a published release to choose another.
It handles the default shallow checkout, caches analysis, prints the report to
the job log and summary, and fails only when ripr could not complete. Details:
[CI strategy](CI.md#composite-action-ripr-check).

What to expect on the first pull request:

- **Where the result is.** Open the `ripr` check on the pull request and read
  its job summary: the same report `ripr check` prints locally. The Action
  posts nothing on the pull request itself.
- **Permissions.** `contents: read` is all it needs, so it behaves the same
  on a pull request from a fork.
- **Time.** Seconds: the Action downloads a prebuilt ripr and reads the
  changed files and their tests. It does not build or run the project, so the
  job needs no language toolchain and no dependency install.
- **Languages.** Rust, Python and TypeScript projects use the same two steps.
- **Cache.** Later pushes to the same pull request reuse the analysis cache.
  GitHub scopes a cache saved by a pull request to that pull request, so a
  new pull request starts without one.

## 1. Generate the workflow

Preview the workflow first; this prints it without writing anything:

```bash
ripr init --ci github --dry-run
```

If the preview pins ripr 0.10.0, stop: 0.10.0 has no `ripr reports ci-packet`,
so that workflow fails; see [CI first hour](QUICKSTART.md#ci-first-hour).
With a newer pin, write it:

```bash
ripr init --ci github
```

Run it at the repository root. GitHub reads workflows only from the
repository's top-level `.github/workflows`, and the generated workflow
analyzes the checkout root, so `ripr init --ci <provider> --root <subdir>`
with a subdirectory of the repository refuses (exit 2) and names the command
to run at the root (`--ci gitlab` has the same rule for `.gitlab-ci.yml`).

The generated
workflow reads two gate repository variables and leaves both unset, so it is
advisory only: it summarizes findings and uploads reports, and the job never
fails.

```text
RIPR_GATE_MODE=
RIPR_GATE_BASELINE=
```

Details: [CI strategy](CI.md), generated workflow section.

What to expect on the first pull request:

- **Where the result is.** The `RIPR advisory reports` check. Read its job
  summary first, then the `ripr-reports` artifact it links. By default, the
  workflow posts one summary comment for eligible findings and updates it
  on later pushes to the same pull request. Fork and Dependabot pull
  requests skip the comment.
- **Which findings appear.** A pull request that changes only Python,
  TypeScript or JavaScript can get a summary comment and changed-line
  annotations. If it also changes Rust production code, those two surfaces
  show Rust findings. Look for the other languages in the job summary and
  in `ripr/pr/check.json` in the artifact.
- **Permissions.** The workflow asks for three, and two are optional:

  | Permission | Used for | To do without it |
  | --- | --- | --- |
  | `contents: read` | checkout | required |
  | `pull-requests: write` | the summary comment, and inline comments when `RIPR_COMMENT_MODE=inline` | set the repository variable `RIPR_SUMMARY_COMMENT=false` and leave `RIPR_COMMENT_MODE` at `off`, then delete the line (`plan` still reads existing comments: lower it to `read`) |
  | `security-events: write` | SARIF upload to code scanning | set `RIPR_UPLOAD_SARIF` to `"false"` in the workflow, then delete the line |

- **Time.** About a minute on a small repository. The workflow checks out
  one commit, and its `Install ripr` step (`fetch-base: true`) fetches only
  the branch it compares with and as much history as the two sides need to
  meet, so a large repository does not pay for every branch's full history.
- **Cache.** As for the Action: reused on later pushes to the same pull
  request.

## 2. Turn on visible-only

Set the repository variable (Settings > Secrets and variables > Actions >
Variables):

```text
RIPR_GATE_MODE=visible-only
```

`visible-only` runs the gate and writes
`target/ripr/reports/gate-decision.json` and `gate-decision.md` without
blocking the job. Review them; do not baseline output that has not been reviewed. A
repository variable is not carried by a pull request, so push or re-run a pull
request after setting it.

Other `RIPR_GATE_MODE` values are `acknowledgeable`, `baseline-check` and
`calibrated-gate`. Decide when to leave `visible-only` with
[blocking readiness](BLOCKING_READINESS.md).

Optional: `RIPR_COMMENT_MODE` is `off` (default), `plan` or `inline` and only
controls ripr's own PR review comments; it does not change gate behavior. The
workflow also uploads SARIF (`RIPR_UPLOAD_SARIF: "true"` in the file), and
GitHub code scanning then shows each diff finding on a changed line as a review
comment from `github-advanced-security[bot]` whatever `RIPR_COMMENT_MODE` says.
Findings ripr could not judge, and findings that tests appear to notice, are
left out of that upload and stay in the `ripr-reports` artifact, so each
comment names a gap. Set `RIPR_UPLOAD_SARIF` to `"false"` in the workflow
to stop those comments.

## 3. Create a baseline

Download the `ripr-reports` artifact from a representative `visible-only` run,
then checkpoint its reviewed gate decision. Inside the artifact the file is
`ripr/reports/gate-decision.json` (the workflow writes it under `target/`).
With the GitHub CLI, using the run's ID:

```bash
gh run download RUN_ID --name ripr-reports --dir /tmp/ripr-reports
ripr baseline create \
  --from /tmp/ripr-reports/ripr/reports/gate-decision.json \
  --out .ripr/gate-baseline.json
```

The command refuses to overwrite an existing output unless
`--force` is passed. Review `.ripr/gate-baseline.json` before committing it in
its own PR, still in `visible-only`. The baseline is scoped to
the pull request the decision came from. To checkpoint the whole repository
instead, build it from a whole-tree `ripr check` with `ripr baseline create
--from-check` (see [Baselining the whole
repository](BASELINE_LEDGER_WORKFLOW.md#baselining-the-whole-repository)).
Full steps and review checklist:
[baseline ledger workflow](BASELINE_LEDGER_WORKFLOW.md).

`create` writes each entry with `reviewed: false`, `owner: null` and
`review_after: null`, and `ripr zero status` then warns that baseline entries
are missing review metadata. No command sets these fields: edit
`.ripr/gate-baseline.json` and fill `owner` and `review_after` (`YYYY-MM-DD`)
under each entry's `review` object before committing. Steps and a `jq` example:
[Review metadata](BASELINE_LEDGER_WORKFLOW.md#review-metadata).

## 4. Enable baseline-check

After the baseline PR is merged, set both variables:

```text
RIPR_GATE_MODE=baseline-check
RIPR_GATE_BASELINE=.ripr/gate-baseline.json
```

Findings already in the baseline stay visible and non-blocking; new
policy-eligible gaps block. Repair a blocked finding with a focused test, or
acknowledge it visibly as the baseline ledger workflow describes.

## Reproduce the CI gate locally

`ripr gate check` is the one-command local form of the workflow's gate: it runs
`ripr review-comments` for `--base..--head`, then `ripr gate evaluate` over that
guidance, so a failing CI gate can be approximated before pushing. It is an
approximation: the workflow's `gate evaluate` also reads the repo-exposure report,
PR labels JSON, SARIF policy, agent verify/receipt evidence and calibration
files, which `gate check` does not take. Commit your
change first; it reads committed history only. The workflow's settings map to
flags:

| Workflow setting | Local flag |
| --- | --- |
| `RIPR_GATE_MODE` | `--mode` (`visible-only`, `acknowledgeable`, `baseline-check`, `calibrated-gate`) |
| `RIPR_GATE_BASELINE` | `--baseline PATH` |
| the PR base branch | `--base origin/main` (the ref the pull request targets) |
| a PR label such as `ripr-waive` | `--label ripr-waive` |

Reproduce a `baseline-check` run:

```bash
ripr gate check --base origin/main --mode baseline-check --baseline .ripr/gate-baseline.json
```

It prints `Wrote ...` lines and exits like `gate evaluate`: 0 for
pass/advisory/acknowledged, 3 for `blocked` (the message names the gap and a
repair route), and 2 for `config_error` (for example a missing baseline). The
decision is written to `target/ripr/reports/gate-decision.json` and `.md`, the
same files the workflow uploads. `gate check` defaults to `--mode
acknowledgeable` when `--mode` is omitted, which differs from the workflow, where
an unset `RIPR_GATE_MODE` skips the gate step entirely. In `acknowledgeable` mode a blocked run
passes once the pull request carries the waiver label:

```bash
ripr gate check --base origin/main --label ripr-waive
```

Locally you assert the label with `--label`; on GitHub you add the `ripr-waive`
label to the pull request. The same run in `visible-only` records the decision
without blocking, which is the input for step 3.

## Why a new gap stayed advisory

`baseline-check` blocks a new gap only when the gate can hand the author a
complete, bounded repair route. If a new gap shows as `advisory` with a reason
such as `incomplete_repair_route: missing repair_target`, nothing is wrong with
the workflow: the gate names the fields it could not fill and stays advisory
rather than block on a repair it cannot describe. `repair_target` is a strong
related test or a production caller to work from, or, when the related tests
are only weak, such as `assert!(f(1) > 0)`, a new test location that ripr
proposes (`kind: proposed`). In Rust, weak tests of that kind therefore do not
keep a gap advisory. For that example's boundary change:

| Mode | Result for the new Rust gap |
| --- | --- |
| `visible-only` | `advisory`; never blocks on findings |
| `acknowledgeable` | `blocked`, unless the pull request carries the waiver label |
| `baseline-check` | `blocked`, unless the baseline already holds the gap |
| `calibrated-gate` (needs a baseline) | `advisory` without calibration input; a new gap blocks only when supplied calibration supports it |

`calibrated-gate` also blocks, with no calibration input, when a changed Rust
source file could not be parsed (an unparsed file under `tests/` did not block
in our runs), or when a changed file is missing from the working
tree ([exit codes](EXIT_CODES.md)). A Python or TypeScript file with a syntax
error did not block it in our runs: `ripr gate check` reported `advisory`. The
generated workflow hands the gate its `ripr check` report as well, and there
an unparsed changed file in any language is a `config_error` (exit `2`) in
every mode. The same boundary change in Python and in
TypeScript (preview analysis) was reported by `ripr check` but did not block in
any mode: `ripr gate check` evaluated no candidate and the generated workflow
listed one non-blocking candidate, and both read `advisory`.

Two Rust cases stayed out of the blocking set in enforcing modes: a crate with
no tests at all (`advisory`, `missing repair_target`, because ripr does not
propose a target for a first test), and a test that only calls the changed
function and asserts nothing (`suppressed`, `static_limitation`). Once the crate
has any test module or test file, a gap in a function no test reaches blocks like
the rest. A gap also stays advisory, with the reason stated, when a test changed
next to it in the pull request. Open `gate-decision.md` for the exact reason on
each candidate.

## When the summary says `blocked`

`blocked` under First-run status means the pull-request analysis did not run,
not that the pull request is blocked. The summary gives the reason on the next
lines:

- `Reason:` names a base branch that is not in the checkout. The generated
  workflow's `Install ripr` step fetches it (`fetch-base: true`); a workflow
  without that line, or a run whose step warned that it could not fetch the
  base, cannot compare against it. Setting `fetch-depth: 0` on the checkout
  also repairs it.
- `No pull request in this run` appears on a manual run (`workflow_dispatch`).
  Repository-wide reports do not need a pull request; the changed-behavior
  findings do.

When the analysis ran and no finding comes with a ready repair, the summary
says `manual review needed` instead, with the reason and one command to read the
findings. That line does not block the pull request either; only the gate
decision can.

## Fork and Dependabot pull requests

The generated workflow runs on `pull_request`, so a pull request from a fork or
from Dependabot gets a read-only `GITHUB_TOKEN`. The steps that write to the
pull request (the summary comment and the inline comments) carry a guard and
are skipped for those heads. The analysis (which also writes the gate
decision) and the `ripr-reports` artifact upload are not guarded and still
run, so a contributor and a maintainer can read the same `gate-decision.md`. SARIF upload needs `security-events: write`; it is
`continue-on-error`, and when it fails the `Explain failed SARIF upload` step
names the usual causes (a read-only token among them) without failing the job.
If a comment step fails on a same-repository pull request, for example because
the workflow's `pull-requests` permission is `read`, the step prints a warning
that names the missing permission and how to turn the comments off, also
without failing the job.
Nothing here makes a fork pull request a trusted run: the workflow does not use
`pull_request_target`, and it should not be changed to.

## Misconfiguration: baseline-check without a baseline

`baseline-check` with no baseline, or an invalid one, is a `config_error` and
the gate exits 2 (could not complete). It never acts as an empty baseline. The
message names the way out: use `visible-only` to start without blocking, then
run `ripr baseline create --from target/ripr/reports/gate-decision.json --out .ripr/gate-baseline.json`,
commit the result and pass it with `--baseline` (`RIPR_GATE_BASELINE`). A
`blocked` decision, by contrast, exits 3.

A `RIPR_GATE_MODE` value that is not a gate mode (`visible_only`, say) also
fails the job: the workflow treats any value other than empty or
`visible-only` as blocking, and the gate refuses the value. In all three
cases the failing `Run RIPR` step's error annotation and the first block of
the job summary state the cause and, for a setup problem, the way out.

## GitLab merge requests

If `ripr init --ci gitlab` says your build is a development version, the
pipeline it writes installs ripr 0.10.0, the latest published release. It
leaves `--check-output` off `ripr review-comments`, because that release rejects
the flag, so the command analyzes the diff again itself. Once the newer release
is published, upgrade ripr and run the `ripr init --ci gitlab --force` command
the note prints, then review the diff.

Steps 2 to 4 above are GitHub-only: they use the GitHub workflow's `RIPR_GATE_MODE`
and `RIPR_GATE_BASELINE` variables. For GitLab, `ripr init --ci gitlab` writes
`.gitlab-ci.yml` with one `ripr-advisory` job that runs only on merge-request
pipelines and has `allow_failure: true`, so it never blocks a merge request. It
runs `ripr check` and `ripr review-comments` and keeps `target/ripr/` as a job
artifact for 14 days. If the repository already has its own `.gitlab-ci.yml`,
init writes nothing and tells you how to add the job from a separate file with
`include:`; `--force` would replace your whole pipeline. It does not post merge-request comments, render SARIF, or
configure gate modes. A `.gitlab-ci.yml` that pins 0.10.0 and passes
`--check-output` fails at that line without failing the pipeline: remove the flag
and its path from the line. For a merge request from a fork, it fetches the target
project's branch as the diff base. It needs no secrets (only public release downloads), so
keep protected CI/CD variables out of merge-request pipelines. To turn it off, delete
the `ripr-advisory` job (or its `include:` entry) from `.gitlab-ci.yml`; "Rolling back" below is GitHub-only.
Details: [CI strategy](CI.md).

## Rolling back

Unset `RIPR_GATE_MODE` to return to advisory-only. The job is
`continue-on-error` unless the mode names a blocking mode.

## Where to go next

- [CI strategy](CI.md): workflow reference, variables and artifacts.
- [Baseline ledger workflow](BASELINE_LEDGER_WORKFLOW.md): baseline creation,
  diff and shrink-only updates.
- [Blocking readiness](BLOCKING_READINESS.md): when each gate mode is ready.
- [Calibrated gate policy](CALIBRATED_GATE_POLICY.md): the mode after
  `baseline-check`.
- [Coming from cargo-mutants](FROM_CARGO_MUTANTS.md): the `missed.txt` and
  exit-`2` equivalents, with a two-command `acknowledgeable` gate.
