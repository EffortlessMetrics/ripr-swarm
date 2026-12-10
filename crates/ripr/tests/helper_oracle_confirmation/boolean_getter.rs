//! Standalone observations for #18531. Each case has exactly one oracle.
use super::Scratch;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;

const LIB: &str = include_str!("../../../../fixtures/rust_boolean_getter_refresh/input/src/lib.rs");
const PATCH: &str = include_str!("../../../../fixtures/rust_boolean_getter_refresh/diff.patch");
const MANIFEST: &str =
    include_str!("../../../../fixtures/rust_boolean_getter_refresh/input/Cargo.toml");

fn check(lib: &str, items: &str, body: &str, exposed: bool) -> Result<(), String> {
    let scratch = Scratch::create()?;
    let source =
        format!("use boolean_refresh::Inventory;\n{items}\n#[test]\nfn observe() {{\n{body}\n}}\n");
    for (path, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", lib),
        ("tests/suite.rs", &source),
        ("change.diff", PATCH),
    ] {
        std::fs::write(scratch.0.join(path), text).map_err(|e| e.to_string())?;
    }
    let result = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Ready,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&result, &OutputFormat::Json)?)
        .map_err(|e| e.to_string())?;
    let findings = json["findings"].as_array().ok_or("no findings list")?;
    let finding = findings
        .iter()
        .find(|f| {
            f["probe"]["family"] == "call_deletion"
                && f["probe"]["expression"] == "self.refresh_low_stock()"
        })
        .ok_or_else(|| format!("refresh call missing: {json}"))?;
    let rows = finding["related_tests"]
        .as_array()
        .ok_or("missing related tests")?;
    assert_eq!(rows.len(), 1, "{body}: {rows:?}");
    assert_eq!(
        finding["classification"] == "exposed",
        exposed,
        "{body}: {finding}"
    );
    if exposed {
        assert_eq!(rows[0]["oracle_strength"], "strong", "{body}");
        assert!(rows[0].get("miss").is_none(), "{body}: {}", rows[0]);
        assert_eq!(finding["ripr"]["discriminate"]["state"], "yes", "{body}");
    }
    Ok(())
}

#[test]
fn boolean_getter_compares_the_active_refresh_on_its_own_receiver() -> Result<(), String> {
    let setup = "let mut inv = Inventory::default();\ninv.receive(5);";
    for assertion in [
        "assert!(inv.is_low());",
        "assert_eq!(inv.is_low(), true);",
        "std::assert_eq!(true, inv.is_low());",
    ] {
        check(LIB, "", &format!("{setup}\n{assertion}"), true)?;
    }
    for body in [
        "let mut inv = Inventory::default();\ninv.receive(20);\nassert!(!inv.is_low());",
        "let mut inv = Inventory::default();\nlet other = Inventory::default();\ninv.receive(5);\nassert!(!other.is_low());",
        "let mut inv = Inventory::default();\ninv.receive(5);\ninv = Inventory::default();\nassert!(!inv.is_low());",
        "let mut inv = Inventory::default();\nassert!(!inv.is_low());\ninv.receive(5);",
        "let mut inv = Inventory::default();\ninv.receive(5);\nassert!(true);",
    ] {
        check(LIB, "", body, false)?;
    }
    // The shared closed-workspace authority refuses explicitly rooted macro paths.
    check(
        LIB,
        "",
        &format!("{setup}\n::std::assert_eq!(true, inv.is_low());"),
        false,
    )?;
    let body = format!("{setup}\nassert!(inv.is_low());");
    check(
        LIB,
        "macro_rules! assert { ($e:expr) => {{ let _ = $e; }} }",
        &body,
        false,
    )?;
    let changed_getter = LIB.replace("        self.low\n", "        self.stock == 5\n");
    check(&changed_getter, "", &body, false)?;
    let duplicate_getter = LIB.to_owned()
        + "\npub struct Alternate; impl Alternate {pub fn is_low(&self) -> bool { true }}\n";
    check(&duplicate_getter, "", &body, false)?;
    let custom_default = LIB.replace("#[derive(Default)]", "")
        + "\nimpl Default for Inventory { fn default() -> Self { Self {stock:0,low:true} } }\n";
    check(&custom_default, "", &body, false)
}
