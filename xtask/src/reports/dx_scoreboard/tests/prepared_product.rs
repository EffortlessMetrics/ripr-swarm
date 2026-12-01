//! Select the native workspace product only for the two behavior fixtures.
//! Package-native Cargo remains the absent/unsupported route; a bad lease fails.

use std::path::Path;
use std::time::Duration;

pub(super) fn binary() -> Result<String, String> {
    select_with(prepared(), || super::build_scoreboard_ripr(&[]))
}

fn select_with(
    prepared: Result<Option<String>, String>,
    cargo: impl FnOnce() -> Result<String, String>,
) -> Result<String, String> {
    match prepared? {
        Some(binary) => Ok(binary),
        None => cargo(),
    }
}

fn prepared() -> Result<Option<String>, String> {
    if !cfg!(target_os = "linux")
        || std::env::var("RIPR_SCOREBOARD_PREPARED_PRODUCT").as_deref() != Ok("1")
        || std::env::var_os(crate::reports::FIXTURE_BINARY_ISOLATE_ENV)
            .is_some_and(|value| value == "1")
    {
        return Ok(None);
    }
    let consumer = match std::env::var("NEXTEST_TEST_NAME").as_deref() {
        Ok(concat!(
            "reports::dx_scoreboard::tests::consumer_checkout::",
            "measured_consumers_use_the_private_pin_and_preserve_the_cached_source"
        )) => "private-pin",
        Ok(concat!(
            "reports::dx_scoreboard::tests::",
            "a_non_draft_checkout_config_still_produces_a_draft_warm_check_sample"
        )) => "draft-mode",
        _ => return Ok(None),
    };
    let root = crate::repo_root()?;
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let script = root.join("tools/ci/scoreboard-product.py");
    let args = [
        "-I",
        crate::path_to_utf8(&script, "scoreboard product owner")?,
        "verify",
        "--root",
        crate::path_to_utf8(&root, "scoreboard workspace")?,
        "--consumer",
        consumer,
        "--test-executable",
        crate::path_to_utf8(&executable, "native scoreboard harness")?,
    ]
    .map(str::to_owned);
    let output = crate::run::run_output_owned_with_timeout(
        "python3",
        &args,
        Duration::from_mins(1),
        "current scoreboard product lease",
    )?;
    let selected = output.trim();
    if selected.is_empty() {
        return Ok(None);
    }
    if selected.lines().count() != 1 || !Path::new(selected).is_absolute() {
        return Err("scoreboard lease returned an invalid executable path".into());
    }
    Ok(Some(selected.to_owned()))
}

#[test]
fn missing_product_uses_cargo_and_refused_product_never_does() -> Result<(), String> {
    let calls = std::cell::Cell::new(0);
    let cargo = || {
        calls.set(calls.get() + 1);
        Ok("cargo-selected".to_string())
    };
    assert_eq!(select_with(Ok(None), cargo)?, "cargo-selected");
    assert_eq!(calls.get(), 1);
    assert_eq!(
        select_with(Ok(Some("native-selected".into())), cargo)?,
        "native-selected"
    );
    assert_eq!(calls.get(), 1);
    let failure = select_with(Err("stale current source".into()), cargo)
        .expect_err("a refused current lease must not silently use Cargo");
    assert_eq!(failure, "stale current source");
    assert_eq!(calls.get(), 1);
    assert_eq!(
        select_with(Ok(None), || Err("Cargo exit 101".into())),
        Err("Cargo exit 101".into())
    );
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn native_scoreboard_product_controls_preserve_source_and_scope() -> Result<(), String> {
    let script = crate::repo_root()?.join("tools/ci/test_scoreboard_product.py");
    let args = [
        "-I",
        "-B",
        crate::path_to_utf8(&script, "scoreboard product controls")?,
        "--cargo",
        env!("CARGO"),
    ]
    .map(str::to_owned);
    let output = crate::run::run_output_owned_with_timeout(
        "python3",
        &args,
        Duration::from_mins(2),
        "native scoreboard product controls",
    )?;
    assert!(output.contains("Ran 15 tests in"), "{output}");
    assert!(output.contains("\nOK\n"), "{output}");
    Ok(())
}
