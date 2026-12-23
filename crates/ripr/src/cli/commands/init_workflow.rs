//! The generated `ripr init --ci github` workflow template.
//!
//! #4386 (slice 1): the GitHub Actions workflow `ripr init` writes used to be
//! a ~2,400-line raw string inline in `init.rs`, dwarfing the command logic
//! around it. This module owns the generated workflow bytes; `init.rs` keeps
//! only the init command surface. The template is stored as a head, the
//! advisory-summary step ([`advisory_summary`], now one `ripr reports
//! ci-summary` call), and a tail, spliced in
//! source order; the assembled bytes are pinned by hash in the test below.
//! `generated_github_actions_workflow` substitutes `@RIPR_...@` placeholders
//! at render time; rendered behavior stays pinned by the
//! `generated_workflow_*` tests in `init.rs` and `commands.rs`, the
//! `tests/generated_review_workflow/main.rs` replay, and `cargo xtask
//! check-workflows`.

#[path = "init_workflow/advisory_summary.rs"]
mod advisory_summary;
#[path = "init_workflow/gitlab_ci.rs"]
mod gitlab_ci;

use crate::agent::loop_commands;

use advisory_summary::ADVISORY_SUMMARY_STEP;

/// The template up to the `Add RIPR advisory summary` step, ending with the
/// blank line before it.
const TEMPLATE_HEAD: &str = r#"name: RIPR

# CI guide: https://github.com/EffortlessMetrics/ripr/blob/main/docs/ADOPTING_IN_CI.md
on:
  pull_request:
    types: [opened, synchronize, reopened, labeled, unlabeled]
  workflow_dispatch:

permissions:
  contents: read
  pull-requests: write # the summary comment and inline comments (RIPR_SUMMARY_COMMENT, RIPR_COMMENT_MODE=inline)
  security-events: write # SARIF upload only (RIPR_UPLOAD_SARIF=true)

env:
  RIPR_UPLOAD_SARIF: "true"
  # Repository variables: Settings > Secrets and variables > Actions > Variables.
  RIPR_GATE_MODE: ${{ vars.RIPR_GATE_MODE || '' }} # empty (advisory), visible-only, acknowledgeable, baseline-check or calibrated-gate
  RIPR_GATE_BASELINE: ${{ vars.RIPR_GATE_BASELINE || '' }}
  RIPR_PILOT_TIMEOUT_MS: ${{ vars.RIPR_PILOT_TIMEOUT_MS || '' }} # optional positive milliseconds; empty keeps the pilot's default deadline
  RIPR_COMMENT_MODE: ${{ vars.RIPR_COMMENT_MODE || 'off' }} # off, plan or inline
  RIPR_SUMMARY_COMMENT: ${{ vars.RIPR_SUMMARY_COMMENT || 'true' }} # "false" turns off the one summary comment on the pull request

defaults:
  run:
    shell: bash

concurrency:
  group: ${{ github.workflow }}-${{ github.event.pull_request.number || github.ref }}-${{ (github.event.action == 'labeled' || github.event.action == 'unlabeled') && github.event.action || 'run' }}
  cancel-in-progress: true

jobs:
  ripr:
    name: RIPR advisory reports
    if: ${{ (github.event.action != 'labeled' && github.event.action != 'unlabeled') || (vars.RIPR_GATE_MODE != '' && vars.RIPR_GATE_MODE != 'visible-only') }}
    runs-on: ubuntu-latest
    # Advisory unless RIPR_GATE_MODE names a blocking mode.
    continue-on-error: ${{ vars.RIPR_GATE_MODE == '' || vars.RIPR_GATE_MODE == 'visible-only' }}
    env:
      PR_NUMBER: ${{ github.event.pull_request.number }}
      PR_HEAD_SHA: ${{ github.event.pull_request.head.sha }}
    steps:
      - uses: actions/checkout@v6
        with:
          ref: ${{ github.event.pull_request.head.sha || github.sha }} # the PR head, where comments are placed
          persist-credentials: false # leaves no token in .git/config

      # The checkout holds one commit. This fetches the one branch the run
      # compares with and deepens both sides until they meet, instead of
      # cloning every branch. The token is passed for this step only.
      - name: Fetch the base branch
        env:
          GH_TOKEN: ${{ github.token }}
          RIPR_BASE_BRANCH: ${{ github.base_ref || github.event.repository.default_branch }}
        run: |
          [ -n "$RIPR_BASE_BRANCH" ] || exit 0
          auth="$(printf 'x-access-token:%s' "$GH_TOKEN" | base64 | tr -d '\n')"
          echo "::add-mask::$auth"
          export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0="http.$GITHUB_SERVER_URL/.extraheader" GIT_CONFIG_VALUE_0="AUTHORIZATION: basic $auth"
          base="origin/$RIPR_BASE_BRANCH"; ref="+refs/heads/$RIPR_BASE_BRANCH:refs/remotes/$base"; head="$(git rev-parse HEAD)"
          stop() { echo "::warning title=RIPR base branch::could not fetch $1 of '$RIPR_BASE_BRANCH'; the Run RIPR step names the repair"; exit 0; }
          if [ "$(git rev-parse --is-shallow-repository)" != true ]; then
            git rev-parse --verify --quiet "$base^{commit}" >/dev/null || git fetch --no-tags --quiet origin "$ref" || stop "the tip"
            exit 0
          fi
          git fetch --no-tags --quiet --depth=50 origin "$ref" "$head" || stop "the tip"
          step=50
          until git merge-base HEAD "$base" >/dev/null 2>&1; do
            if [ "$step" -gt 1600 ]; then
              git fetch --no-tags --quiet --unshallow origin "$ref" "$head" || stop "the full history"
              break
            fi
            git fetch --no-tags --quiet --deepen="$step" origin "$ref" "$head" || stop "more history"
            step=$((step * 2))
          done

      - name: Remove checked-in RIPR artifacts
        run: rm -rf target/ripr target/ci # a pull request must not supply its own RIPR inputs

@RIPR_PIN_FIRST_LINE@
      # its commands; that release's ripr-check action installs it (SHA-256 checked).
      - name: Install ripr
        id: install
        uses: EffortlessMetrics/ripr/.github/actions/ripr-check@v@RIPR_VERSION@
        with:
          version: @RIPR_VERSION@
          install-only: true

      - uses: actions/cache@55cc8345863c7cc4c66a329aec7e433d2d1c52a9 # v6.1.0; reuses unchanged files' analysis
        with:
          path: ${{ runner.temp }}/ripr-cache
          key: ripr-cache-@RIPR_VERSION@-${{ runner.os }}-${{ github.event.pull_request.head.sha || github.sha }}
          restore-keys: ripr-cache-@RIPR_VERSION@-${{ runner.os }}-

      - name: Capture existing RIPR inline comments
        if: always() && github.event_name == 'pull_request' && env.RIPR_COMMENT_MODE != 'off'
        continue-on-error: true
        env:
          GH_TOKEN: ${{ github.token }}
        run: |
          gh api --paginate --slurp "repos/$GITHUB_REPOSITORY/pulls/$PR_NUMBER/comments" \
            | ripr pr-comments existing --root . --raw -

      - name: Run RIPR
        env:
          RIPR_CACHE_DIR: ${{ runner.temp }}/ripr-cache
        run: ripr reports ci-packet --root .

      - name: Publish RIPR summary comment
        if: always() && github.event_name == 'pull_request' && env.RIPR_SUMMARY_COMMENT != 'false' && github.event.pull_request.head.repo.full_name == github.repository && github.actor != 'dependabot[bot]' && hashFiles('target/ripr/review/comments.json') != ''
        continue-on-error: true
        env:
          GH_TOKEN: ${{ github.token }}
        run: |
          gh api --paginate --slurp "repos/$GITHUB_REPOSITORY/issues/$PR_NUMBER/comments" \
            | ripr pr-comments summary --root . --raw - --pull-request "$PR_NUMBER" --head-sha "$PR_HEAD_SHA" --run-url "$GITHUB_SERVER_URL/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID"
          while IFS=$'\t' read -r method endpoint request message; do
            gh api --method "$method" "repos/$GITHUB_REPOSITORY/$endpoint" --input "$request" </dev/null >/dev/null || { echo "::warning title=RIPR comment publish failed::RIPR could not write to this pull request (gh error above). The usual cause is a job token without pull-requests: write. To stop writing, set the RIPR_SUMMARY_COMMENT variable to false and keep RIPR_COMMENT_MODE off."; exit 1; }
            echo "$message"
          done < target/ripr/review/summary/summary.tsv

      - name: Publish RIPR inline comments
        if: always() && github.event_name == 'pull_request' && env.RIPR_COMMENT_MODE == 'inline' && github.event.pull_request.head.repo.full_name == github.repository && github.actor != 'dependabot[bot]' && hashFiles('target/ripr/review/comment-publish-plan.json') != ''
        continue-on-error: true
        env:
          GH_TOKEN: ${{ github.token }}
        run: |
          ripr pr-comments requests --root . --pull-request "$PR_NUMBER" --head-sha "$PR_HEAD_SHA"
          while IFS=$'\t' read -r method endpoint request message; do
            gh api --method "$method" "repos/$GITHUB_REPOSITORY/$endpoint" --input "$request" </dev/null >/dev/null || { echo "::warning title=RIPR comment publish failed::RIPR could not write to this pull request (gh error above). The usual cause is a job token without pull-requests: write. To stop writing, set the RIPR_SUMMARY_COMMENT variable to false and keep RIPR_COMMENT_MODE off."; exit 1; }
            echo "$message"
          done < target/ripr/review/publish/requests.tsv

"#;

/// The template from the first upload step through the last.
const TEMPLATE_TAIL: &str = r#"      - name: Upload RIPR report artifacts
        if: always()
        continue-on-error: true
        uses: actions/upload-artifact@v7
        with:
          name: ripr-reports
          path: |
            target/ripr
            target/ci
          if-no-files-found: ignore
          retention-days: 14

      - name: Upload RIPR diff findings
        id: sarif_findings
        if: always() && env.RIPR_UPLOAD_SARIF == 'true' && github.event_name == 'pull_request' && hashFiles('target/ripr/reports/ripr-findings.sarif') != ''
        continue-on-error: true # a code-scanning outage must not fail the gate (#2009)
        uses: github/codeql-action/upload-sarif@v4
        with:
          sarif_file: target/ripr/reports/ripr-findings.sarif
          category: ripr-findings

      - name: Upload RIPR repo seams
        id: sarif_seams
        if: always() && env.RIPR_UPLOAD_SARIF == 'true' && github.event_name != 'pull_request' && hashFiles('target/ripr/reports/ripr-seams.sarif') != ''
        continue-on-error: true
        uses: github/codeql-action/upload-sarif@v4
        with:
          sarif_file: target/ripr/reports/ripr-seams.sarif
          category: ripr-seams

      - name: Explain failed SARIF upload
        if: always() && (steps.sarif_findings.outcome == 'failure' || steps.sarif_seams.outcome == 'failure')
        continue-on-error: true
        run: echo '::warning title=RIPR SARIF upload failed::A SARIF upload step failed, so its results may not be in the Security tab. Usual causes include a private repository without GitHub Code Security, code scanning not being available, or a read-only token (fork or Dependabot pull request); it can also be a transient GitHub outage or a rejected SARIF file, so open the log of the failed upload step for the exact error. The rest of the RIPR report is unaffected. If code scanning is not wanted, set RIPR_UPLOAD_SARIF to false in this workflow.'
"#;

/// The unrendered workflow template, pinned by hash below. The only
/// substitutions between this and the written file are the render-time
/// `@RIPR_...@` placeholder replacements below.
fn generated_workflow_template() -> String {
    TEMPLATE_HEAD.to_owned() + ADVISORY_SUMMARY_STEP + TEMPLATE_TAIL
}

/// Newest ripr release on crates.io. `init --ci github` pins this in the
/// generated workflow when the generating binary is NEWER (unreleased), so
/// the install step always resolves (#5208). Released generators pin
/// themselves and render byte-identical output to before.
///
/// Bump together with the package version in the release commit, and
/// publish from that commit — never for a release candidate (#5208, #5244
/// review). A constant bumped only after publication would travel behind
/// the version it names, so the just-published generator would warn and
/// pin its predecessor on every release. A stale constant (bump forgotten)
/// degrades the same loud way: warn and pin the older release, always
/// resolvable, never an unresolvable pin. See docs/RELEASE.md Post-Publish
/// for the procedure and the release-commit-to-publication window.
const LATEST_RELEASED_VERSION: &str = "0.10.0";

/// Parse `major.minor.patch`; `None` for anything else. Unknown shapes fail
/// toward "unreleased": an unrecognized generator version must never become
/// a `--version` pin CI cannot resolve.
fn parse_release_version(text: &str) -> Option<(u64, u64, u64)> {
    let (major, rest) = text.split_once('.')?;
    let (minor, patch) = rest.split_once('.')?;
    if patch.contains('.') {
        return None;
    }
    Some((
        major.parse().ok()?,
        minor.parse().ok()?,
        patch.parse().ok()?,
    ))
}

/// Version the generated workflow's install step pins for a generator
/// reporting `generator_version`: the generator itself when it names a
/// released version (at most the latest release), else the latest release.
/// The caller warns on stderr when the two differ (#5208).
pub(super) fn workflow_install_version(generator_version: &str) -> String {
    let latest = parse_release_version(LATEST_RELEASED_VERSION);
    let own = parse_release_version(generator_version);
    match (latest, own) {
        (Some(latest), Some(own)) if own <= latest => generator_version.to_string(),
        _ => LATEST_RELEASED_VERSION.to_string(),
    }
}

/// Historical pin-comment first line, byte-for-byte: released generators
/// keep it so their output is unchanged (#5208). Only the first line is
/// substituted — the rest of the install-step comment (prebuilt download,
/// cache, upgrade route) is version-independent (#5236).
const RELEASED_PIN_FIRST_LINE: &str =
    "      # Pinned to the ripr that generated this workflow. The steps below use";

/// Install-step comment first line for a workflow pinning `pinned`,
/// generated by `generator_version` (#5208). A fallback pin must not keep
/// the "generated this workflow" claim: that version did not generate it.
pub(super) fn install_pin_first_line(generator_version: &str, pinned: &str) -> String {
    if pinned == generator_version {
        RELEASED_PIN_FIRST_LINE.to_string()
    } else {
        format!(
            "      # Pinned to released ripr {pinned} ({generator_version} is unreleased). The steps below use"
        )
    }
}

pub(super) fn generated_github_actions_workflow() -> String {
    generated_workflow_for_version(env!("CARGO_PKG_VERSION"))
}

pub(super) fn generated_gitlab_ci_yaml() -> String {
    gitlab_ci::generated_gitlab_ci_yaml()
}

pub(super) fn generated_ci_workflow(ci: &crate::cli::commands_options::InitCi) -> String {
    use crate::cli::commands_options::InitCi;
    match ci {
        InitCi::Github => generated_github_actions_workflow(),
        InitCi::Gitlab => generated_gitlab_ci_yaml(),
    }
}

/// Render the workflow as a generator reporting `version` would.
/// Parameterized so tests pin released and unreleased renderings without
/// rebuilding the binary (#5208).
pub(super) fn generated_workflow_for_version(version: &str) -> String {
    let pinned = workflow_install_version(version);
    let first_line = install_pin_first_line(version, &pinned);
    generated_workflow_template()
        .replace("@RIPR_VERSION@", &pinned)
        .replace("@RIPR_PIN_FIRST_LINE@", &first_line)
        .replace(
            "target/ripr/pilot/repo-exposure.json",
            loop_commands::PILOT_BEFORE_SNAPSHOT_ARTIFACT,
        )
        .replace(
            "target/ripr/pilot/after.repo-exposure.json",
            loop_commands::PILOT_AFTER_SNAPSHOT_ARTIFACT,
        )
        .replace(
            "target/ripr/agent/agent-packet.json",
            loop_commands::EDITOR_AGENT_PACKET_ARTIFACT,
        )
        .replace(
            "target/ripr/agent/agent-brief.json",
            loop_commands::EDITOR_AGENT_BRIEF_ARTIFACT,
        )
        .replace(
            "target/ripr/agent/agent-verify.json",
            loop_commands::EDITOR_AGENT_VERIFY_ARTIFACT,
        )
        .replace(
            "target/ripr/agent/agent-receipt.json",
            loop_commands::EDITOR_AGENT_RECEIPT_ARTIFACT,
        )
        .replace(
            "target/ripr/workflow/before.repo-exposure.json",
            loop_commands::WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
        )
        .replace(
            "target/ripr/workflow/after.repo-exposure.json",
            loop_commands::WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
        )
        .replace(
            "target/ripr/workflow/workflow.json",
            loop_commands::WORKFLOW_MANIFEST_ARTIFACT,
        )
        .replace(
            "target/ripr/workflow/agent-seam-packets.json",
            loop_commands::WORKFLOW_AGENT_SEAM_PACKETS_ARTIFACT,
        )
        .replace(
            "target/ripr/workflow/agent-packet.json",
            loop_commands::WORKFLOW_AGENT_PACKET_ARTIFACT,
        )
        .replace(
            "target/ripr/workflow/agent-brief.json",
            loop_commands::WORKFLOW_AGENT_BRIEF_ARTIFACT,
        )
        .replace(
            "target/ripr/workflow/agent-verify.json",
            loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT,
        )
        .replace(
            "target/ripr/reports/agent-receipt.json",
            loop_commands::WORKFLOW_AGENT_RECEIPT_ARTIFACT,
        )
        .replace(
            "target/ripr/workflow/agent-status.json",
            loop_commands::WORKFLOW_AGENT_STATUS_ARTIFACT,
        )
        .replace(
            "target/ripr/workflow/agent-status.md",
            loop_commands::WORKFLOW_AGENT_STATUS_MARKDOWN_ARTIFACT,
        )
        .replace(
            "target/ripr/workflow/agent-review-summary.json",
            loop_commands::WORKFLOW_AGENT_REVIEW_SUMMARY_ARTIFACT,
        )
        .replace(
            "target/ripr/workflow/agent-review-summary.md",
            loop_commands::WORKFLOW_AGENT_REVIEW_SUMMARY_MARKDOWN_ARTIFACT,
        )
}

#[cfg(test)]
#[path = "init_workflow_template_pin_tests.rs"]
mod template_pin_tests;

#[cfg(test)]
#[path = "init_workflow_install_version_tests.rs"]
mod install_version_tests;
