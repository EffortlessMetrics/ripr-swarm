# Badge Adoption Guide

This guide describes external-adoption guidance for repo-scoped public `ripr`
README badges and the narrower, preconditioned `ripr+` badge.

## Hard rules

1. README badges must be **repo-scoped**, not PR/diff-scoped.
2. Badge JSON must be **generated**, not hand-authored.
3. External `ripr+` adoption must not depend on `ripr` repo-only `xtask`
   internals.
4. Do not publish a `ripr+` badge unless the downstream repo has an explicit
   supported path that writes `target/ripr/reports/test-efficiency.json`.

See [BADGE_POLICY.md](BADGE_POLICY.md) for the product contract and allowed
claims.

## Artifact model

For a plain `ripr` repo badge, generate and retain both artifacts:

- Native audit artifact:
  `target/ripr/reports/repo-ripr-badge.json`
- Public Shields endpoint:
  `badges/ripr.json`

For a `ripr+` repo badge, generate and retain both artifacts:

- Native audit artifact:
  `target/ripr/reports/repo-ripr-plus-badge.json`
- Public Shields endpoint:
  `badges/ripr-plus.json`

The native artifact must remain policy-rich (`kind`, `scope`, `basis`, plus
counts). The public endpoint must be a compact four-field Shields payload.

## Validation guardrails

Fail badge refresh when a non-repo badge leaks into public endpoints.

Validate native repo artifact:

```bash
jq -e '
  (.kind == "ripr" or .kind == "ripr_plus")
  and .scope == "repo"
  and .basis == "canonical_actionable_gap"
  and (.message | type == "string")
  and (.color | type == "string")
' target/ripr/reports/repo-ripr-badge.json
```

Validate public Shields artifact:

```bash
jq -e '
  .schemaVersion == 1
  and (.label == "ripr" or .label == "ripr+")
  and (.message | type == "string")
  and (.color | type == "string")
  and ((keys | sort) == ["color", "label", "message", "schemaVersion"])
' badges/ripr.json
```

## Current portability boundary for `ripr+`

`ripr+` formats read `target/ripr/reports/test-efficiency.json`.

If that file is missing, `badge-plus-*` and `repo-badge-plus-*` formats render a
neutral badge-generator-safe response instead of exiting nonzero:

```json
{
  "schemaVersion": 1,
  "label": "ripr+",
  "message": "needs test-efficiency",
  "color": "lightgrey"
}
```

Native JSON uses the same badge schema and includes the diagnostic in
`warnings[]`. The neutral badge is not a measured `ripr+` value; generate the
report before publishing or enforcing a `ripr+` count.

Today that report is typically produced by:

```bash
cargo xtask test-efficiency-report
```

That command is appropriate for this repository, but external repositories
should not be required to copy or vendor repo-private `xtask` internals.
In this repository, `cargo xtask badges` and `cargo xtask badges --check`
run this producer before rendering repo `ripr+` badge artifacts.

### Productization target

Provide a public command contract that external repositories can call directly.
That contract does not exist in the current `ripr reports` CLI; the current
`ripr reports` subcommands are `index`, `ci-packet`, `ci-summary`, `gap-ledger`,
`kani`, `ts-limitations`, and `ts-false-actionable`; none of them writes
`test-efficiency.json`.
A future portable command must write
`target/ripr/reports/test-efficiency.json` without requiring downstream repos to
copy this repository's `xtask` wrapper.

Until a public contract like this exists, recommend:

- external repos can adopt plain `ripr` badge flows now;
- external repos adopt `ripr+` only when they already have a supported
  `test-efficiency.json` generation path.

### Minimum `test-efficiency.json` shape

The current badge parser expects this top-level shape:

```json
{
  "schema_version": "0.1",
  "tests": [
    {
      "name": "test_name",
      "class": "smoke_only",
      "path": "tests/example.rs",
      "reached_owners": ["crate::module::owner"]
    }
  ],
  "metrics": {
    "tests_scanned": 1,
    "reason_counts": {
      "smoke_oracle_only": 1
    }
  }
}
```

Recognized `class` values and reason strings are defined in
[BADGE_POLICY.md](BADGE_POLICY.md#test-efficiency-vocabulary-locked).

The parser accepts additional top-level fields under report schema `0.1`,
including optional `explanation` and advisory `status: "not_run"`. It derives
badge counts from the test ledger and metrics; it does not propagate the report
status into the badge status. An accepted empty ledger therefore establishes
input compatibility, not test-efficiency evidence or a badge availability claim.
Changing the report version requires a coordinated reader change: the current
parser rejects versions other than `0.1`. JSON object key order is immaterial
to this parser.

## Recommended downstream command sequence

### Plain `ripr` badge

```bash
mkdir -p target/ripr/reports badges

ripr check \
  --root . \
  --mode ready \
  --format repo-badge-json \
  > target/ripr/reports/repo-ripr-badge.json

ripr check \
  --root . \
  --mode ready \
  --format repo-badge-shields \
  > badges/ripr.json

jq -e '
  .kind == "ripr"
  and .scope == "repo"
  and .basis == "canonical_actionable_gap"
' target/ripr/reports/repo-ripr-badge.json

jq -e '
  .schemaVersion == 1
  and .label == "ripr"
  and ((keys | sort) == ["color", "label", "message", "schemaVersion"])
' badges/ripr.json
```

### Conditional `ripr+` badge

First generate `target/ripr/reports/test-efficiency.json` through a supported
downstream mechanism. In this repository that source is
`cargo xtask test-efficiency-report`; external repositories should not copy that
private wrapper. Do not run the `ripr+` commands below until the JSON file
exists and is part of the downstream repo's badge refresh contract.

For the local checked-in badge endpoints, prefer `cargo xtask badges` or
`cargo xtask badges --check`; those wrappers regenerate the test-efficiency
report before requesting repo `ripr+` badge formats.

```bash
jq -e '.schema_version' target/ripr/reports/test-efficiency.json

ripr check \
  --root . \
  --mode ready \
  --format repo-badge-plus-json \
  > target/ripr/reports/repo-ripr-plus-badge.json

jq -e '
  .kind == "ripr_plus"
  and .scope == "repo"
  and .basis == "canonical_actionable_gap"
' target/ripr/reports/repo-ripr-plus-badge.json

ripr check \
  --root . \
  --mode ready \
  --format repo-badge-plus-shields \
  > badges/ripr-plus.json

jq -e '
  .schemaVersion == 1
  and .label == "ripr+"
  and ((keys | sort) == ["color", "label", "message", "schemaVersion"])
' badges/ripr-plus.json
```

## CI workflow shape

Prefer a **scheduled/manual badge refresh workflow** that opens a dedicated PR,
not silent endpoint mutation in unrelated product PRs.

Minimum properties:

- trigger: `workflow_dispatch` and schedule;
- pin released `ripr` version;
- generate native + Shields artifacts;
- for `ripr+`, generate or provide `test-efficiency.json` through an explicit
  downstream-supported path;
- validate `kind`/`scope`/`basis` and Shields schema;
- open a narrowly scoped badge refresh PR.

### Copyable workflow for the plain `ripr` badge

Save as `.github/workflows/ripr-badge.yml`. It installs the released `ripr`
with the `ripr-check` Action (checksum verified), writes and validates both
artifacts with the commands above, and opens or updates one pull request from
the branch `ripr-badge-refresh` when `badges/ripr.json` differs from the
default branch. This job can push a branch and open a pull request, so pin
both actions to full commit SHAs rather than tags. For `ripr-check`, use the
commit of a release tag that carries `.github/actions/ripr-check/action.yml`
with the `install-only` input (`v0.11.0` or later, once published); an older
tag without it cannot run this job.

```yaml
name: ripr badge refresh
on:
  workflow_dispatch:
  schedule:
    - cron: '17 5 * * 1'
permissions:
  contents: read
jobs:
  refresh:
    runs-on: ubuntu-latest
    permissions:
      contents: write
      pull-requests: write
    steps:
      - uses: actions/checkout@<commit SHA>
        with:
          ref: ${{ github.event.repository.default_branch }}
      - uses: EffortlessMetrics/ripr/.github/actions/ripr-check@<commit SHA of a release tag>
        with:
          install-only: true
      - name: Generate and validate the badge files
        run: |
          mkdir -p target/ripr/reports badges
          ripr check --root . --mode ready --format repo-badge-json > target/ripr/reports/repo-ripr-badge.json
          ripr check --root . --mode ready --format repo-badge-shields > badges/ripr.json
          jq -e '.kind == "ripr" and .scope == "repo" and .basis == "canonical_actionable_gap"' target/ripr/reports/repo-ripr-badge.json
          jq -e '.schemaVersion == 1 and .label == "ripr" and ((keys | sort) == ["color", "label", "message", "schemaVersion"])' badges/ripr.json
      - name: Open or update the badge refresh pull request
        env:
          GH_TOKEN: ${{ github.token }}
          BASE: ${{ github.event.repository.default_branch }}
        run: |
          git config user.name "github-actions[bot]"
          git config user.email "41898282+github-actions[bot]@users.noreply.github.com"
          git checkout -B ripr-badge-refresh
          git add badges/ripr.json
          open="$(gh pr list --head ripr-badge-refresh --state open --json number,isCrossRepository --jq '.[] | select(.isCrossRepository | not) | .number')"
          if git diff --cached --quiet -- badges/ripr.json; then
            echo "badges/ripr.json matches the default branch"
            if [ -n "$open" ]; then
              gh pr close "$open" --comment "The badge on the default branch is already current."
              git push origin --delete ripr-badge-refresh
            fi
            exit 0
          fi
          git commit -m "chore: refresh the ripr badge"
          if git fetch --quiet --depth=1 origin ripr-badge-refresh 2>/dev/null && git diff --quiet FETCH_HEAD -- badges/ripr.json; then
            echo "ripr-badge-refresh already proposes this badge"
          else
            git push --force origin HEAD:ripr-badge-refresh
          fi
          if [ -z "$open" ]; then
            gh pr create --base "$BASE" --head ripr-badge-refresh \
              --title "chore: refresh the ripr badge" \
              --body "Regenerated badges/ripr.json with ripr check --format repo-badge-shields."
          fi
```

Notes:

- The checkout names the default branch, so a manual run started from another
  branch still measures and proposes the default branch only. The one-commit
  checkout is enough: the repo badge reads the whole tree, not a diff.
- `git add` fails the job when `badges/` is ignored, instead of reporting an
  unchanged badge forever. A badge that again matches the default branch
  closes a stale open pull request, and an unchanged proposal is not pushed
  again.
- The pull request step needs the repository setting **Allow GitHub Actions to
  create and approve pull requests** (Settings, Actions, General). Without it
  the push succeeds and `gh pr create` is refused; open the pull request by
  hand from the pushed branch.
- Workflow runs for a pull request opened with the workflow token wait until
  a user with write access approves them. Use a GitHub App token or a
  personal token in `GH_TOKEN` and the checkout to avoid that.
- `target/` is not committed; upload `target/ripr/reports/repo-ripr-badge.json`
  with `actions/upload-artifact` if the native audit artifact must be kept.
- This workflow covers the plain `ripr` badge only. For `ripr+`, add the
  conditional commands above only when the repository produces
  `test-efficiency.json`, and extend `git add` and both `git diff` checks to
  `badges/ripr-plus.json`.

## README usage

Use repo-specific endpoint URLs, e.g.:

```md
[![ripr](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2FOWNER%2FREPO%2Fmain%2Fbadges%2Fripr.json)](https://github.com/EffortlessMetrics/ripr/blob/main/docs/BADGE_POLICY.md)
[![ripr+](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2FOWNER%2FREPO%2Fmain%2Fbadges%2Fripr-plus.json)](https://github.com/EffortlessMetrics/ripr/blob/main/docs/BADGE_POLICY.md)
```

## Allowed vs forbidden badge claims

Allowed wording should stay in static-evidence language (repair gaps,
actionable findings, receipt model).

Forbidden wording includes claims like:

- 100% tested
- mutation clean
- all mutants killed
- full coverage
- no bugs
- complete test adequacy

## Adoption roadmap

1. Productize portable test-efficiency report generation.
2. Add badge endpoint verification UX (`ripr badge verify` or equivalent).
3. Add generated CI template support for badge refresh.
4. Keep this guide synchronized with policy and output schema.
