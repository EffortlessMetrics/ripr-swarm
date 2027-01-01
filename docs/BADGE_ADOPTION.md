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

In version 0.10.0, `ripr badge verify` exits 2 with `unknown command "badge"`.
Use `jq` to require exactly one JSON document matching the
[released Shields schema](https://github.com/EffortlessMetrics/ripr/blob/c08d474a92d0edf97ad1e3d444ecb73fc5d439de/schemas/badges/shields-endpoint.schema.json).

```bash
jq -es '
  length == 1 and (.[0] |
    .schemaVersion == 1
    and (.label == "ripr" or .label == "ripr+")
    and (.message | type == "string" and length >= 1 and length <= 80)
    and (.color | type == "string" and length >= 1 and length <= 40)
    and (keys == ["color", "label", "message", "schemaVersion"]))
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
set -e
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

jq -es --slurpfile native target/ripr/reports/repo-ripr-badge.json '
  def count: type == "number" and (tostring | test("^[0-9]+$"));
  length == 1 and ($native | length == 1) and
  ($native[0] | .kind == "ripr" and
    .scope == "repo" and .basis == "canonical_actionable_gap" and
    .label == "ripr" and (.counts.analyzed_seams | count and . > 0) and
    (.counts.unsuppressed_exposure_gaps | count)) and
  (.[0] | keys == ["color","label","message","schemaVersion"] and
    .schemaVersion == 1 and .label == "ripr" and
    (.message | type == "string" and length >= 1 and length <= 80) and
    (.color | type == "string" and length >= 1 and length <= 40) and
    .message == $native[0].message and .color == $native[0].color)
' badges/ripr.json
```

Version 0.10.0 can produce identical green badges and native audits for a
README-only project, Python or TypeScript alone, malformed Rust, and valid
Rust with only constants. All report zero gaps and zero analyzed seams.
If `counts.analyzed_seams` is zero, the check stops for manual review.
Check the project root, source files and Rust syntax before publishing,
even if the crate legitimately has no seams. Zero gaps still pass when
RIPR analyzed at least one seam.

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

jq -es '
  length == 1 and (.[0] |
    .schemaVersion == 1 and .label == "ripr+"
    and (.message | type == "string" and length >= 1 and length <= 80)
    and (.color | type == "string" and length >= 1 and length <= 40)
    and (keys == ["color", "label", "message", "schemaVersion"]))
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

Save this as `.github/workflows/ripr-badge.yml`. Reserve
`ripr-badge-refresh` for this workflow and run it from the default branch.
It runs every Monday at 05:17 UTC or on manual dispatch. The read-only job
checks the [Linux x64 release](https://github.com/EffortlessMetrics/ripr/releases/tag/v0.10.0)
against a fixed SHA-256 before running it. That tag has no `ripr-check` Action.
The job requires a positive integer for `counts.analyzed_seams`. In this
release the plain badge message must show the exact nonnegative integer
gap count.

```yaml
name: ripr badge refresh
on:
  workflow_dispatch:
  schedule:
    - cron: '17 5 * * 1'
permissions:
  contents: read
concurrency: ripr-badge-refresh
defaults:
  run:
    shell: bash
env:
  BASE: ${{ github.event.repository.default_branch }}
jobs:
  generate:
    if: github.ref == format('refs/heads/{0}', github.event.repository.default_branch)
    runs-on: ubuntu-latest
    outputs:
      badge: ${{ steps.render.outputs.badge }}
    steps:
      - uses: actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803 # v6.1.0
        with:
          persist-credentials: false
      - name: Install ripr 0.10.0
        run: |
          [[ "$GITHUB_REF" == "refs/heads/$BASE" && "$BASE" != ripr-badge-refresh ]]
          bin=$(mktemp -d)
          cd "$bin"
          asset=ripr-server-v0.10.0-x86_64-unknown-linux-gnu.tar.gz
          curl -fsSL --proto '=https' --retry 3 -o ripr.tar.gz \
            "https://github.com/EffortlessMetrics/ripr/releases/download/v0.10.0/$asset"
          echo '3a75096539009bbfca879de4b66aaf036004287a32348b7e224f90741255a742  ripr.tar.gz' | sha256sum -c -
          tar -xzf ripr.tar.gz ./ripr
          [[ "$(./ripr --version)" == 'ripr 0.10.0' ]]
          echo "$PWD" >> "$GITHUB_PATH"
      - name: Generate and validate both files
        id: render
        run: |
          [[ ! -L badges && ! -L badges/ripr.json ]]
          mkdir -p target/ripr/reports badges
          native=target/ripr/reports/repo-ripr-badge.json
          ripr check --root . --mode ready --format repo-badge-json > "$native"
          ripr check --root . --mode ready --format repo-badge-shields > badges/ripr.json
          jq -es --slurpfile native "$native" '
            def count: type == "number" and (tostring | test("^[0-9]+$"));
            length == 1 and ($native | length == 1) and
            ($native[0] | .schema_version == "0.6" and .kind == "ripr" and
              .scope == "repo" and .basis == "canonical_actionable_gap" and
              .label == "ripr" and (.counts.analyzed_seams | count and . > 0) and
              (.counts.unsuppressed_exposure_gaps | count) and
              .message == (.counts.unsuppressed_exposure_gaps | tostring)) and
            (.[0] | keys == ["color","label","message","schemaVersion"] and
              .schemaVersion == 1 and .label == "ripr" and
              (.message | type == "string" and length >= 1 and length <= 80) and
              (.color | type == "string" and length >= 1 and length <= 40) and
              .message == $native[0].message and .color == $native[0].color)
          ' badges/ripr.json
          git add -- badges/ripr.json
          changed=$(git diff --cached --name-only)
          if [[ -z "$changed" ]]; then
            echo "The default branch already has this badge."
          else
            [[ "$changed" == badges/ripr.json ]]
            badge=$(base64 -w0 < badges/ripr.json)
            echo "badge=$badge" >> "$GITHUB_OUTPUT"
          fi
      - uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2
        with:
          name: ripr-badge-audit
          path: target/ripr/reports/repo-ripr-badge.json
          if-no-files-found: error

  propose:
    needs: generate
    if: needs.generate.outputs.badge != ''
    runs-on: ubuntu-latest
    permissions:
      contents: write
      pull-requests: write
    steps:
      - uses: actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803 # v6.1.0
      - name: Open or update the badge PR
        env:
          GH_TOKEN: ${{ github.token }}
          BADGE: ${{ needs.generate.outputs.badge }}
        run: |
          branch=ripr-badge-refresh
          ref=refs/heads/$branch
          repo=repos/$GITHUB_REPOSITORY
          [[ "$GITHUB_REF" == "refs/heads/$BASE" && "$BASE" != "$branch" ]]
          [[ -n "$BADGE" && "$(git rev-parse HEAD)" == "$GITHUB_SHA" ]]
          pulls=$(gh api --method GET "$repo/pulls" -f state=open -f head="$GITHUB_REPOSITORY_OWNER:$branch")
          remote=$(git ls-remote --heads origin "$ref")
          tip=$GITHUB_SHA
          if [[ -z "$remote" ]]; then
            jq -e '. == []' <<< "$pulls"
          else
            git fetch --no-tags --depth=1 origin "$ref"
            tip=$(git rev-parse FETCH_HEAD)
            [[ "$remote" == "$tip"$'\t'"$ref" ]]
            number=$(jq -er --arg tip "$tip" --arg branch "$branch" '
              select(length == 1) | .[0] | select(.state == "open" and
                .base.ref == env.BASE and .base.sha == env.GITHUB_SHA and
                .base.repo.full_name == env.GITHUB_REPOSITORY and
                .head.ref == $branch and .head.repo.full_name == env.GITHUB_REPOSITORY and
                .head.sha == $tip and .user.login == "github-actions[bot]") | .number
            ' <<< "$pulls")
            gh api "$repo/pulls/$number/files" | jq -e '
              length == 1 and .[0].filename == "badges/ripr.json" and
              (.[0].status == "added" or .[0].status == "modified")'
            git read-tree "$tip"
          fi
          # Change only the badge in the index. Never check out PR code.
          blob=$(base64 -d <<< "$BADGE" | git hash-object -w --stdin)
          git update-index --add --cacheinfo "100644,$blob,badges/ripr.json"
          changed=$(git diff --cached --name-only "$tip")
          if [[ -z "$changed" ]]; then
            echo "The open PR already proposes this badge."
            exit 0
          fi
          [[ "$changed" == badges/ripr.json ]]
          git config user.name "github-actions[bot]"
          git config user.email "41898282+github-actions[bot]@users.noreply.github.com"
          title="chore: refresh the ripr badge"
          tree=$(git write-tree)
          commit=$(git commit-tree "$tree" -p "$tip" -m "$title")
          default=$(gh api "$repo" --jq .default_branch)
          [[ "$default" == "$BASE" ]]
          git fetch --no-tags --depth=1 origin "refs/heads/$BASE"
          [[ "$(git rev-parse FETCH_HEAD)" == "$GITHUB_SHA" ]]
          latest=$(git ls-remote --heads origin "$ref")
          [[ "$latest" == "$remote" ]]
          git push origin "$commit:$ref"
          if [[ -z "$remote" ]]; then
            gh pr create --base "$BASE" --head "$branch" --title "$title" \
              --body "Generated badges/ripr.json with ripr 0.10.0."
          fi
```

After validation, the native audit stays in the run artifacts. If validation
fails, rerun the plain badge commands locally to inspect the audit. If the
badge already matches the default branch, the write job is skipped. Review
any stale PR by hand.

Only a changed, validated `badges/ripr.json` reaches the write job. It opens
a PR from the reserved branch or appends a commit to an existing one. An
update requires exactly one open Actions bot PR in the same repository,
targeting the current default branch and changing only that file. An
identical proposal needs no push.

A failed fetch, moved base, unowned branch or rejected push stops the job.
The checks, push and PR creation are separate operations. Inspect the branch
and PR before retrying. After a merge, retire the reserved branch before
the next update.

If **Allow GitHub Actions to create and approve pull requests** is off under
Settings → Actions → General, open the PR manually from the pushed branch
and finish it by hand. Runs for PRs opened with the workflow token can
require approval by someone with write access.

This example covers plain `ripr` only. Keep `ripr+` separate unless the
repository already produces `test-efficiency.json` as described above.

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
