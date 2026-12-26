#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::{
    LATEST_RELEASED_VERSION, generated_workflow_for_version, parse_release_version,
    workflow_install_version,
};

/// Released generators pin themselves, whatever the release (#5208).
/// The constant itself is in the loop: the release commit carries
/// `own == latest`, so a published generator must self-pin rather than
/// fall back to its predecessor (#5244 review).
#[test]
fn install_version_pins_the_generator_when_released() {
    for version in ["0.10.0", "0.9.0", "0.1.0", LATEST_RELEASED_VERSION] {
        assert_eq!(workflow_install_version(version), version, "{version}");
    }
}

/// The composite Action's default `version` is the same release the
/// generated workflow falls back to, so the two install routes cannot
/// drift apart when `LATEST_RELEASED_VERSION` advances.
#[test]
fn composite_action_default_version_tracks_the_latest_release() {
    let action = include_str!("../../../../../.github/actions/ripr-check/action.yml");
    let expected = format!("default: '{LATEST_RELEASED_VERSION}'");
    assert!(
        action.contains(&expected),
        "update the `version` default in .github/actions/ripr-check/action.yml to {LATEST_RELEASED_VERSION}"
    );
}

/// A version that always exceeds the release constant, so this test
/// stays unreleased no matter how far the constant advances (a hardcoded
/// `0.11.0` would rot into a released version at the next bump).
fn version_beyond_latest_release() -> Result<String, String> {
    let (major, minor, _) = parse_release_version(LATEST_RELEASED_VERSION)
        .ok_or_else(|| "LATEST_RELEASED_VERSION must parse".to_string())?;
    Ok(format!("{major}.{}.0", minor + 1))
}

/// Unreleased generators pin the latest release, never themselves (#5208).
/// Only the derived version: a hardcoded future version (however far
/// off) rots into a released version when the constant reaches it
/// (#5244 review).
#[test]
fn install_version_pins_the_latest_release_when_unreleased() -> Result<(), String> {
    let version = version_beyond_latest_release()?;
    assert_eq!(
        workflow_install_version(&version),
        LATEST_RELEASED_VERSION,
        "{version}"
    );
    Ok(())
}

/// Unknown shapes fail toward the resolvable pin (#5208).
#[test]
fn install_version_treats_unparseable_versions_as_unreleased() {
    for version in ["", "garbage", "0.10", "v0.9.0", "0.10.0-rc1", "1.2.3.4"] {
        assert_eq!(
            workflow_install_version(version),
            LATEST_RELEASED_VERSION,
            "{version:?}"
        );
    }
}

/// The constant must parse, and must never lead the package version: a
/// constant ahead of the package would self-pin unreleased generators
/// and silently defeat #5208. It travels with the package version in
/// the release commit (see docs/RELEASE.md Post-Publish); the equality
/// case is the published generator self-pinning, not a violation.
#[test]
fn latest_released_constant_is_ordered_behind_the_package() -> Result<(), String> {
    let latest = parse_release_version(LATEST_RELEASED_VERSION)
        .ok_or_else(|| "LATEST_RELEASED_VERSION must parse".to_string())?;
    let package = parse_release_version(env!("CARGO_PKG_VERSION"))
        .ok_or_else(|| "CARGO_PKG_VERSION must parse".to_string())?;
    assert!(
        latest <= package,
        "LATEST_RELEASED_VERSION ({LATEST_RELEASED_VERSION}) leads the package ({})",
        env!("CARGO_PKG_VERSION")
    );
    Ok(())
}

/// The install step names one version twice, the action tag and its
/// `version` input, and the workflow has no other install route (#5409).
fn assert_single_action_pin(workflow: &str, pinned: &str) {
    let uses = format!(
        "        uses: EffortlessMetrics/ripr/.github/actions/ripr-check@v{pinned}\n        with:\n          version: {pinned}\n          install-only: true\n"
    );
    assert!(workflow.contains(&uses), "missing action pin {pinned}");
    assert_eq!(
        workflow.matches("ripr/.github/actions/ripr-check@").count(),
        1,
        "one install route"
    );
    assert!(
        !workflow.contains("cargo install") && !workflow.contains("releases/download"),
        "the template keeps no second installer"
    );
    assert!(!workflow.contains("@RIPR_"), "unsubstituted placeholder");
}

/// Released rendering keeps the historical pin comment first line and
/// self-pins the action tag and version (#5208, #5236, #5409).
#[test]
fn released_rendering_pins_itself_with_the_historical_comment() {
    let workflow = generated_workflow_for_version("0.10.0");
    assert_single_action_pin(&workflow, "0.10.0");
    assert!(
        workflow.contains(
            "      # Pinned to the ripr that generated this workflow. The steps below use\n"
        ),
        "missing historical comment"
    );
}

/// Unreleased rendering pins the latest release and says why (#5208,
/// #5236, #5409).
#[test]
fn unreleased_rendering_pins_the_latest_release_with_an_honest_comment() -> Result<(), String> {
    let future = version_beyond_latest_release()?;
    let workflow = generated_workflow_for_version(&future);
    assert_single_action_pin(&workflow, LATEST_RELEASED_VERSION);
    assert!(
        !workflow.contains(&format!("@v{future}"))
            && !workflow.contains(&format!("version: {future}")),
        "must not name the unreleased version"
    );
    assert!(
        workflow.contains(&format!(
            "      # Pinned to released ripr {LATEST_RELEASED_VERSION} ({future} is unreleased). The steps below use\n"
        )),
        "missing honest comment"
    );
    assert!(
        !workflow.contains("Pinned to the ripr that generated this workflow"),
        "must not keep the self-pin claim"
    );
    Ok(())
}

/// The action the template names must accept the inputs it passes: an
/// `install-only` input that skips `ripr check` and the action's own cache
/// step (the generated workflow caches separately), and `version` (#5409).
#[test]
fn composite_action_accepts_the_template_inputs() {
    let action = include_str!("../../../../../.github/actions/ripr-check/action.yml");
    assert!(
        action.contains("\n  install-only:\n"),
        "no install-only input"
    );
    assert!(action.contains("\n  version:\n"), "no version input");
    // #17925: the template's one-commit checkout relies on `fetch-base`.
    assert!(action.contains("\n  fetch-base:\n"), "no fetch-base input");
    assert!(
        action.contains(
            "    - name: Run ripr check\n      id: check\n      if: inputs.install-only != 'true'\n"
        ),
        "install-only must skip the check step"
    );
    assert!(
        action.contains("      if: inputs.cache == 'true' && inputs.install-only != 'true'\n"),
        "install-only must skip the action's cache step"
    );
}
