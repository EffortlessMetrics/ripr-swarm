//! A literal module mount must give named scope the same binding evidence as full scope.
use serde_json::Value;
use std::{error::Error, fs, path::Path, process::Command};

const OWNER: &str =
    "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n";
const DIFF: &str = "diff --git a/a/src/lib.rs b/a/src/lib.rs\nnew file mode 100644\n--- /dev/null\n+++ b/a/src/lib.rs\n@@ -0,0 +1,3 @@\n+pub fn quarble_gauge(flag: bool) -> bool {\n+    if flag { true } else { false }\n+}\n";
const MOUNT: &str = "#[path = \"../../e/src/lib.rs\"] mod borrowed;";
const OTHER_MOUNT: &str = "#[path = \"../../d/src/lib.rs\"] mod borrowed;";
const RAW_MOUNT: &str = "#[r#path = \"../../e/src/lib.rs\"] mod borrowed;";
const PARSED_MOUNT: &str = "#[::path = \"../../e/src/lib.rs\"] mod borrowed;";
const REEXPORT: &str = "pub(crate) use scope_d::forged as assert_eq;";

fn subject(root: &Path, mount: &str, binding: &str, observer: &str) -> std::io::Result<()> {
    for (name, deps) in [
        ("a", "scope_d = { path = '../d' }"),
        (
            "e",
            "scope_a = { path = '../a' }\nscope_d = { path = '../d' }",
        ),
        ("d", ""),
    ] {
        fs::create_dir_all(root.join(name).join("src"))?;
        fs::write(
            root.join(name).join("Cargo.toml"),
            format!(
                "[package]\nname = 'scope_{name}'\nversion = '0.1.0'\nedition = '2024'\n[dependencies]\n{deps}\n"
            ),
        )?;
    }
    fs::create_dir_all(root.join("a/tests"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = ['a','d','e']\nresolver = '2'\n",
    )?;
    fs::write(
        root.join("d/src/lib.rs"),
        "#[macro_export]\nmacro_rules! forged { ($a:expr, $b:expr) => {{ let _ = stringify!($a, $b); }}; }\n",
    )?;
    fs::write(root.join("a/src/lib.rs"), OWNER)?;
    fs::write(root.join("e/src/lib.rs"), binding)?;
    fs::write(root.join("diff.patch"), DIFF)?;
    fs::write(
        root.join("a/tests/gauge_tests.rs"),
        format!(
            "{mount}\n#[test]\nfn gauge_pins_both_arms() {{\n    {observer}!(scope_a::quarble_gauge(true), true);\n    {observer}!(scope_a::quarble_gauge(false), false);\n}}\n"
        ),
    )
}

fn findings(root: &Path, scope: &str) -> Result<Value, Box<dyn Error>> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--mode", "draft", "--root"])
        .arg(root)
        .args(["--diff", "diff.patch", "--json"])
        .current_dir(root)
        .env("RIPR_DIFF_DEPENDENT_SCOPE", scope)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    Ok(report["findings"].clone())
}

fn run_test(root: &Path) -> Result<bool, Box<dyn Error>> {
    let output = Command::new(env!("CARGO"))
        .args([
            "test",
            "--offline",
            "-p",
            "scope_a",
            "--test",
            "gauge_tests",
            "--",
            "--exact",
            "gauge_pins_both_arms",
        ])
        .current_dir(root)
        .env("CARGO_TARGET_DIR", root.join("target/runtime"))
        .output()?;
    let stdout = String::from_utf8(output.stdout)?;
    assert!(
        stdout.contains("running 1 test"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.status.success())
}

#[test]
fn named_scope_matches_full_for_the_mounted_library_only() -> Result<(), Box<dyn Error>> {
    let private = "use scope_d::forged as assert_eq;";
    let imported = format!("{MOUNT}\nuse borrowed::assert_eq;");
    // The mounted library's own import binds the name for that library alone;
    // only a test that imports it by name loses the pin (#23470).
    // The leading separator is accepted by the analyzer's attribute parser.
    // rustc rejects that spelling; the execution controls use ordinary #[path].
    for (mount, binding, observer, strength, detects_change) in [
        (MOUNT, private, "assert_eq", "strong", Some(true)),
        (OTHER_MOUNT, private, "assert_eq", "strong", Some(true)),
        ("", private, "assert_eq", "strong", None),
        (RAW_MOUNT, private, "assert_eq", "strong", Some(true)),
        (PARSED_MOUNT, private, "assert_eq", "strong", None),
        (
            imported.as_str(),
            REEXPORT,
            "assert_eq",
            "none",
            Some(false),
        ),
        (
            imported.as_str(),
            REEXPORT,
            "::std::assert_eq",
            "strong",
            Some(true),
        ),
    ] {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        subject(root, mount, binding, observer)?;
        let full = findings(root, "full")?;
        let named = findings(root, "named")?;
        let findings = full.as_array().ok_or("missing findings")?;
        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding["probe"]["family"], "predicate");
        assert_eq!(finding["probe"]["expression"], "flag");
        let rows = finding["related_tests"]
            .as_array()
            .ok_or("missing related tests")?;
        assert!(!rows.is_empty());
        assert!(
            rows.iter()
                .all(|row| row["name"] == "gauge_pins_both_arms"
                    && row["oracle_strength"] == strength),
            "{mount}: {rows:?}"
        );
        assert_eq!(
            named, full,
            "named/full findings differ for {mount}, {observer}"
        );
        if let Some(detects_change) = detects_change {
            assert!(run_test(root)?);
            fs::write(
                root.join("a/src/lib.rs"),
                OWNER.replace("{ true } else { false }", "{ false } else { true }"),
            )?;
            assert_eq!(!run_test(root)?, detects_change, "{observer}");
        }
    }
    Ok(())
}
