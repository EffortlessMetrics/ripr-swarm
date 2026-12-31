//! #22376: hidden compact rows name a finding id when `explain FILE:LINE`
//! would refuse because another finding shares the line.
#![cfg(feature = "lang-rust")]

use std::path::Path;

use ripr::app::explain_finding_with_config;
use ripr::config::RiprConfig;
use ripr::output::human::render;
use ripr::{CheckInput, Mode, check_workspace};

const FIXTURE: &str = "macro_passthrough_sibling_item_macro_binding";
const HIDDEN_ID: &str = "probe:src_lib.rs:return_value:c71d52af";

#[test]
fn hidden_row_id_reaches_explain_in_one_step() -> Result<(), String> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(FIXTURE);
    let output = check_workspace(CheckInput {
        root: fixture.join("input"),
        diff_file: Some(fixture.join("diff.patch")),
        mode: Mode::Fast,
        include_unchanged_tests: true,
        ..Default::default()
    })?;
    let report = render(&output);
    let hidden_block = report
        .split_once("Hidden:")
        .map(|(_, tail)| tail)
        .ok_or_else(|| format!("report omitted Hidden:\n{report}"))?;
    assert!(
        hidden_block.contains("; id: probe:src_lib.rs:return_value:c71d52af"),
        "hidden row must print the finding id:\n{report}"
    );
    assert!(
        !hidden_block.contains("kind: return_value"),
        "compact hidden must not fall back to the legacy row shape:\n{report}"
    );

    let config = RiprConfig::default();
    let miss = explain_finding_with_config(
        CheckInput {
            root: fixture.join("input"),
            diff_file: Some(fixture.join("diff.patch")),
            mode: Mode::Fast,
            include_unchanged_tests: true,
            ..Default::default()
        },
        "src/lib.rs:2",
        &config,
    );
    assert!(
        miss.is_err(),
        "shared FILE:LINE must still refuse as ambiguous"
    );

    let explained = explain_finding_with_config(
        CheckInput {
            root: fixture.join("input"),
            diff_file: Some(fixture.join("diff.patch")),
            mode: Mode::Fast,
            include_unchanged_tests: true,
            ..Default::default()
        },
        HIDDEN_ID,
        &config,
    )?;
    assert!(
        explained.contains("no_static_path") && explained.contains("return_value"),
        "id selector must explain the hidden finding: {explained}"
    );
    Ok(())
}
