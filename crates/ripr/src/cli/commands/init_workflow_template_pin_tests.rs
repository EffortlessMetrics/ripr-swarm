#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::generated_workflow_template;
use sha2::{Digest, Sha256};

/// #4386: the extraction had to be byte-preserving, so this pinned the
/// SHA-256 of the pre-extraction inline raw string
/// (`9a9779116f239c59173b929cebb044c5de3685577c8218ff89cb8f7c7c9a4315`,
/// base commit 08de7c3bf). The pin now guards against unintended template
/// edits; the intended changes since extraction replaced the toolchain,
/// rust-cache, and `cargo install` steps with the prebuilt release
/// download and the analysis-cache restore, and the advisory summary's
/// shell with `ripr reports ci-summary`. #5208 replaced the pin-comment
/// first line with the `@RIPR_PIN_FIRST_LINE@` placeholder (the only
/// template-bytes change on top of #5236; see the diff), merged with the
/// #5428 ci-packet step replacement. #5409 moved the comment JSON work
/// into `ripr pr-comments existing|requests`, the summary flags into the
/// workflow env, and the setting docs into docs/CI.md (385 → 150 rendered
/// lines). #4452 moved pull-request number, head SHA, and repository
/// interpolations out of `run:` shell text into step `env:`, and
/// re-measured the hash below. #11145 added the SARIF upload step ids and
/// the `Explain failed SARIF upload` step, and re-measured it again. #11205 exposed the
/// optional pilot timeout repository variable and re-measured it. #6245
/// added the Windows x64 zip route, the Windows ARM64 unsupported error and
/// the fail-closed integrity/archive handling to the install step, and
/// re-measured it once more. #11206 added the fork and Dependabot guard to
/// the inline comment step and re-measured it. #14300 limited the repo
/// seam SARIF upload to manual runs and re-measured it. #5409 replaced the
/// inline installer with the release's `ripr-check` action
/// (`install-only`), moved the PR number and head SHA into job `env:`,
/// used the runner's own `GITHUB_REPOSITORY`, and re-measured it.
/// #17342 pointed the header's setup link at docs/ADOPTING_IN_CI.md
/// instead of docs/CI.md (a link-only byte change) and re-measured it.
/// #17655 made a failed comment write print a warning naming the
/// `pull-requests: write` cause, and re-measured it. #17925 replaced the
/// `fetch-depth: 0` checkout with a one-commit checkout and the install
/// step's `fetch-base: true`, and re-measured it.
/// The unrendered template is the stable identity:
/// rendering additionally substitutes the install version, the pin
/// first line, and artifact paths, which the `generated_workflow_*` and
/// `install_version_*` tests pin at the rendered level.
/// #21851: optional `RIPR_SUPPRESSION_POLICY` repository variable for
/// ci-packet; removed the workflow env comment block header to stay within
/// the #5409 150-line bar and re-measured.
const TEMPLATE_SHA256: &str = "a6143868d1191c18a9a0ef880fbb265704f1dd6f5c5b057a805191ccaa6d67bb";

#[test]
fn template_matches_the_pinned_bytes() {
    let hex: String = Sha256::digest(generated_workflow_template().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(hex, TEMPLATE_SHA256);
}
