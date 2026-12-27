//! The effect-carrier written-field type gate admits a field only when its
//! type is the std item, not a workspace item that merely shares a std name
//! (#18001). Each case writes a small crate whose `receive` gained
//! `self.refresh_low_stock(sku);`, asserts only the whole log (which cannot
//! hold the written `low_stock`), and reads the finding classification through
//! `check_workspace` (the production path). An admitted carrier bounds the
//! written state, so the log equality is not credited; a refused carrier keeps
//! the conservative whole-object reading and credits it.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-std-shadow-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("src")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

/// Template: `{PRELUDE}` holds shadowing items, `{LOW}` the written field type
/// and `{NEW}` its constructor.
/// The authored-ledger verdict-corpus subject (before the diff).
const LEDGER: &str =
    include_str!("../../../fixtures/rust-verdict-corpus/subjects/authored-ledger/src/lib.rs.txt");
const STD_IMPORT: &str = "use std::collections::{BTreeMap, BTreeSet};";
const RECEIVE_END: &str =
    "        self.log.push(Event::Received { sku: sku.to_string(), qty });\n    }";

/// The ledger after the case diff: `receive` gained `refresh_low_stock`.
/// `import` replaces the std collections import, `field` the written field's
/// type; `bufwriter` swaps the set writes for `= None`.
fn render(import: &str, field: &str, bufwriter: bool) -> String {
    let mut source = LEDGER
        .replace(STD_IMPORT, import)
        .replace(
            "low_stock: BTreeSet<String>,",
            &format!("low_stock: {field},"),
        )
        .replace(
            RECEIVE_END,
            &RECEIVE_END.replace("\n    }", "\n        self.refresh_low_stock(sku);\n    }"),
        );
    if bufwriter {
        source = source
            .replace(
                "self.low_stock.insert(sku.to_string());",
                "self.low_stock = None;",
            )
            .replace("self.low_stock.remove(sku);", "self.low_stock = None;")
            .replace("self.low_stock.contains(sku)", "self.low_stock.is_some()");
    }
    source
}

/// Changed line: the inserted `self.refresh_low_stock(sku);` in `receive`.
fn classification(source: &str) -> Result<String, String> {
    let line = source
        .lines()
        .position(|line| line.trim() == "self.refresh_low_stock(sku);")
        .ok_or("no call line")?
        + 1;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{prev},0 +{line},1 @@\n+        self.refresh_low_stock(sku);\n",
        prev = line - 1
    );
    let scratch = Scratch::create()?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), source).map_err(|error| error.to_string())?;
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    let finding = findings
        .iter()
        .find(|finding| finding["probe"]["family"] == "call_deletion")
        .ok_or_else(|| format!("no call_deletion finding: {json}"))?;
    Ok(finding["classification"]
        .as_str()
        .ok_or("no classification")?
        .to_string())
}

const STD_SETS: &str = "use std::collections::{BTreeMap, BTreeSet};";
const MAP_ONLY: &str = "use std::collections::BTreeMap;";
const FIELD: &str = "BTreeSet<String>";

/// The written field is bounded by std types, so the whole-log equality
/// cannot hold `low_stock` and is not credited.
const BOUNDED: &str = "weakly_exposed";
/// The carrier is refused, so the conservative whole-object reading credits
/// the log equality.
///
/// #17712: on the public history join the #12010 identity gate does not
/// credit that whole-log equality either, so a refused carrier reads
/// `weakly_exposed` (swarm main: `exposed`). Until the credit returns these
/// cases cannot tell a refused carrier from a bounded one by class.
const REFUSED: &str = "weakly_exposed";

fn assert_classified(source: String, expected: &str) -> Result<(), String> {
    assert_eq!(classification(&source)?, expected);
    Ok(())
}

#[test]
fn real_std_collection_field_stays_admitted() -> Result<(), String> {
    assert_classified(render(STD_SETS, FIELD, false), BOUNDED)
}

#[test]
fn type_alias_named_like_std_refuses_the_gate() -> Result<(), String> {
    let import = format!("{MAP_ONLY}\npub struct Tracked<T>(T);\ntype BTreeSet<T> = Tracked<T>;");
    assert_classified(render(&import, "BTreeSet<String>", false), REFUSED)
}

#[test]
fn struct_named_like_std_refuses_the_gate() -> Result<(), String> {
    let import = format!("{MAP_ONLY}\npub struct BTreeSet<T>(T);");
    assert_classified(render(&import, "BTreeSet<String>", false), REFUSED)
}

#[test]
fn imported_non_std_item_named_like_std_refuses_the_gate() -> Result<(), String> {
    let import = format!("{MAP_ONLY}\nuse my::BTreeSet;");
    assert_classified(render(&import, "BTreeSet<String>", false), REFUSED)
}

#[test]
fn option_bufwriter_file_field_is_refused() -> Result<(), String> {
    let import = format!("{MAP_ONLY}\nuse std::fs::File;\nuse std::io::BufWriter;");
    assert_classified(render(&import, "Option<BufWriter<File>>", true), REFUSED)
}

#[test]
fn root_group_import_judges_each_path_by_its_own_root() -> Result<(), String> {
    // A std first path must not hide a non-std name later in a root-level
    // group (`use {std::.., my::BTreeSet};`).
    let import = "use {std::collections::BTreeMap, my::BTreeSet};";
    assert_classified(render(import, "BTreeSet<String>", false), REFUSED)?;
    // Control: a root-level group of std paths only stays admitted.
    let import = "use {std::collections::BTreeMap, std::collections::BTreeSet};";
    assert_classified(render(import, FIELD, false), BOUNDED)
}
