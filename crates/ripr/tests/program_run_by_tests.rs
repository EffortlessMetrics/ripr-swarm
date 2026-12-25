//! #21323: a package's integration tests may only start its built program.
//! Code no test is seen calling then carries that limit instead of a gap's
//! advice. No test is credited and no class changes.
use ripr::domain::StaticLimitKind;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const LIB: &str = "pub fn run(x: u32) -> u32 {\n    double_it(x)\n}\n\nfn double_it(x: u32) -> u32 {\n    x * 3\n}\n";
const MAIN: &str = "fn main() {\n    println!(\"{}\", subject::run(2));\n}\n";
const HARNESS: &str =
    "// The program under test.\nconst PROGRAM: &str = env!(\"CARGO_BIN_EXE_subject\");\n";
const NAMED: &str = "\n#[test]\nfn double_it_prints() {\n    helper::expect(\"6\");\n}\n";

fn manifest(name: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n")
}

/// The findings on the changed line of `double_it`.
fn check(name: &str, files: &[(&str, String)]) -> Result<Vec<Finding>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("program_run_by_tests")
        .join(name);
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())
    };
    write(
        "Cargo.toml",
        &format!(
            "{}[workspace]\nmembers = [\"other\"]\n",
            manifest("subject")
        ),
    )?;
    write("other/Cargo.toml", &manifest("other"))?;
    write("other/src/main.rs", "fn main() {}\n")?;
    write("src/main.rs", MAIN)?;
    for (path, text) in files {
        write(path, text)?;
    }
    let changed = files
        .iter()
        .find(|(path, _)| *path == "src/lib.rs")
        .and_then(|(_, text)| text.lines().nth(5))
        .ok_or("no changed line")?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -6,1 +6,1 @@\n-{}\n+{changed}\n",
            changed.replace("* 3", "* 2")
        ),
    )?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if report.findings.is_empty() {
        return Err(format!("{name}: no finding on the changed line"));
    }
    Ok(report.findings)
}

fn limited(findings: &[Finding]) -> bool {
    findings.iter().any(|finding| {
        finding.static_limit_kind == Some(StaticLimitKind::RustSubprocessBinaryReachUnresolved)
    })
}

#[test]
fn code_behind_the_program_names_the_limit_and_keeps_its_class() -> Result<(), String> {
    let run = check(
        "harness",
        &[
            ("src/lib.rs", LIB.to_string()),
            ("tests/lib.rs", format!("{HARNESS}{NAMED}")),
        ],
    )?;
    let plain = check(
        "no_harness",
        &[
            ("src/lib.rs", LIB.to_string()),
            ("tests/lib.rs", NAMED.to_string()),
        ],
    )?;
    assert!(limited(&run), "{run:?}");
    assert!(!limited(&plain), "{plain:?}");
    let classes = |findings: &[Finding]| {
        findings
            .iter()
            .map(|finding| finding.class.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(classes(&run), classes(&plain));
    let step = run
        .iter()
        .find_map(|finding| finding.recommended_next_step.as_deref())
        .ok_or("no next step")?;
    assert!(step.contains("tests/lib.rs:2"), "{step}");
    assert!(step.contains("does not establish a missing test"), "{step}");
    Ok(())
}

/// #21363: a line whose syntax ripr does not classify has the same limit.
#[test]
fn an_unclassified_line_behind_the_program_names_the_limit_too() -> Result<(), String> {
    let library = LIB.replace("    x * 3\n", "    let y = x * 3;\n    y\n");
    let unit = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn unrelated() {\n        assert_eq!(1 + 1, 2);\n    }\n}\n";
    let found = check(
        "unclassified",
        &[
            ("src/lib.rs", format!("{library}{unit}")),
            ("tests/lib.rs", format!("{HARNESS}{NAMED}")),
        ],
    )?;
    assert!(
        found
            .iter()
            .any(|finding| finding.class.as_str() == "static_unknown"),
        "{found:?}"
    );
    assert!(limited(&found), "{found:?}");
    Ok(())
}

/// A test elsewhere whose name holds the owner's name is no test of the
/// owner; one beside the owner may be, so its gap stays.
#[test]
fn a_test_only_named_like_the_code_does_not_hide_the_limit() -> Result<(), String> {
    let library = LIB.replace("double_it", "record");
    let named = "    #[test]\n    fn scrolling_past_a_record_stops() {\n        assert_eq!(\"a\".len(), 1);\n    }\n";
    let program = format!("{HARNESS}{NAMED}");
    let elsewhere = check(
        "named_elsewhere",
        &[
            ("src/lib.rs", format!("{library}\nmod other;\n")),
            (
                "src/other.rs",
                format!("#[cfg(test)]\nmod tests {{\n{named}}}\n"),
            ),
            ("tests/lib.rs", program.clone()),
        ],
    )?;
    assert!(limited(&elsewhere), "{elsewhere:?}");
    let beside = check(
        "named_beside",
        &[
            (
                "src/lib.rs",
                format!("{library}\n#[cfg(test)]\nmod tests {{\n{named}}}\n"),
            ),
            ("tests/lib.rs", program),
        ],
    )?;
    assert!(!limited(&beside), "{beside:?}");
    Ok(())
}

/// The sixth line is a `const` outside any function.
#[test]
fn a_constant_behind_the_program_names_the_limit_too() -> Result<(), String> {
    let library =
        "pub fn run(x: u32) -> u32 {\n    x + BASE\n}\n\n// The start.\nconst BASE: u32 = 4 * 3;\n";
    let found = check(
        "constant",
        &[
            ("src/lib.rs", library.to_string()),
            ("tests/lib.rs", format!("{HARNESS}{NAMED}")),
        ],
    )?;
    assert!(limited(&found), "{found:?}");
    Ok(())
}

const METER: &str = "pub struct Meter;

impl Meter {
    pub fn record(x: u32) -> u32 {
        // Three per unit.
        x * 3
    }
}

pub fn run(x: u32) -> u32 {
    Meter::record(x)
}

mod other;
";

const LOG: &str = "struct Log(Vec<u32>);

impl Log {
    fn record(&mut self, x: u32) {
        self.0.push(x);
    }
    fn scroll(&mut self) {
        self.record(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scrolls() {
        let mut log = Log(Vec::new());
        log.scroll();
        assert_eq!(log.0.len(), 1);
    }
}
";

/// `scroll` calls another type's `record`. That chain of names is no reason to
/// send the reader to `src/other.rs`; one that really leads to the change is.
#[test]
fn a_chain_of_same_named_functions_does_not_hide_the_limit() -> Result<(), String> {
    let program = format!("{HARNESS}{NAMED}");
    let names_only = check(
        "chain_of_names",
        &[
            ("src/lib.rs", METER.to_string()),
            ("src/other.rs", LOG.to_string()),
            ("tests/lib.rs", program.clone()),
        ],
    )?;
    assert!(limited(&names_only), "{names_only:?}");
    let traced = check(
        "chain_to_the_change",
        &[
            ("src/lib.rs", METER.to_string()),
            (
                "src/other.rs",
                LOG.replace(
                    "assert_eq!",
                    "assert!(crate::run(2) > 0);\n        assert_eq!",
                ),
            ),
            ("tests/lib.rs", program),
        ],
    )?;
    assert!(!limited(&traced), "{traced:?}");
    Ok(())
}

#[test]
fn a_mention_of_the_program_that_is_not_code_names_no_limit() -> Result<(), String> {
    for (name, text) in [
        ("comment", "// env!(\"CARGO_BIN_EXE_subject\")\n"),
        ("text", "const T: &str = \"env!(CARGO_BIN_EXE_subject)\";\n"),
        ("lookup", "const T: &str = \"cargo_bin(name)\";\n"),
    ] {
        let found = check(
            name,
            &[
                ("src/lib.rs", LIB.to_string()),
                ("tests/lib.rs", format!("{text}{NAMED}")),
            ],
        )?;
        assert!(!limited(&found), "{name}: {found:?}");
    }
    Ok(())
}

#[test]
fn another_packages_program_test_names_no_limit() -> Result<(), String> {
    let found = check(
        "other_package",
        &[
            ("src/lib.rs", LIB.to_string()),
            ("tests/lib.rs", NAMED.to_string()),
            ("other/tests/run.rs", HARNESS.replace("subject", "other")),
        ],
    )?;
    assert!(!limited(&found), "{found:?}");
    Ok(())
}

#[test]
fn a_unit_test_that_calls_the_code_keeps_its_own_reading() -> Result<(), String> {
    let unit = "#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn doubles() {\n        assert_eq!(double_it(1), 3);\n    }\n}\n";
    let found = check(
        "unit_test",
        &[
            ("src/lib.rs", format!("{LIB}{unit}")),
            ("tests/lib.rs", format!("{HARNESS}{NAMED}")),
        ],
    )?;
    assert!(!limited(&found), "{found:?}");
    Ok(())
}
