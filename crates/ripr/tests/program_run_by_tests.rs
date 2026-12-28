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

/// The findings on the changed line of `double_it`, the sixth line of
/// `src/lib.rs` or else of `src/main.rs`.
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
    let (source, changed) = files
        .iter()
        .find(|(path, _)| matches!(*path, "src/lib.rs" | "src/main.rs"))
        .and_then(|(path, text)| Some((path, text.lines().nth(5)?)))
        .ok_or("no changed line")?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/{source} b/{source}\n--- a/{source}\n+++ b/{source}\n@@ -6,1 +6,1 @@\n-{}\n+{changed}\n",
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

const UNRELATED: &str = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn unrelated() {\n        assert_eq!(1 + 1, 2);\n    }\n}\n";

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
    let found = check(
        "unclassified",
        &[
            ("src/lib.rs", format!("{library}{UNRELATED}")),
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

/// A unit test beside the code that never calls it does not hide the limit.
#[test]
fn an_unrelated_unit_test_in_the_file_keeps_the_limit() -> Result<(), String> {
    for (name, unit) in [
        ("beside_checked", UNRELATED.to_string()),
        (
            "beside_unchecked",
            UNRELATED.replace("assert_eq!(1 + 1, 2)", "let _ = 1"),
        ),
    ] {
        let found = check(
            name,
            &[
                ("src/lib.rs", format!("{LIB}{unit}")),
                ("tests/lib.rs", format!("{HARNESS}{NAMED}")),
            ],
        )?;
        assert!(limited(&found), "{name}: {found:?}");
    }
    Ok(())
}

/// Only code Cargo builds into this package's integration tests, and only a
/// program of this package, says that its tests run the program.
#[test]
fn only_a_built_test_that_names_the_packages_own_program_counts() -> Result<(), String> {
    let call =
        |name: &str| format!("fn program() {{\n    assert_cmd::Command::cargo_bin({name});\n}}\n");
    for (name, path, text, expected) in [
        ("own_name", "tests/lib.rs", call("\"subject\""), true),
        (
            "package_name",
            "tests/lib.rs",
            call("env!(\"CARGO_PKG_NAME\")"),
            true,
        ),
        ("foreign_name", "tests/lib.rs", call("\"other\""), false),
        (
            "cfg_off",
            "tests/lib.rs",
            format!("#[cfg(any())]\n{HARNESS}"),
            false,
        ),
        (
            "cfg_file",
            "tests/lib.rs",
            format!("#![cfg(feature = \"cli\")]\n{HARNESS}"),
            false,
        ),
        (
            "unit_directory",
            "src/tests/h.rs",
            HARNESS.to_string(),
            false,
        ),
        ("data_file", "tests/ui/input.rs", HARNESS.to_string(), false),
        (
            "own_directory",
            "tests/ui/main.rs",
            HARNESS.to_string(),
            true,
        ),
    ] {
        let found = check(name, &[("src/lib.rs", LIB.to_string()), (path, text)])?;
        assert_eq!(limited(&found), expected, "{name}: {found:?}");
    }
    let shared = check(
        "shared_module",
        &[
            ("src/lib.rs", LIB.to_string()),
            ("tests/common/mod.rs", HARNESS.to_string()),
            ("tests/lib.rs", format!("mod common;\n{NAMED}")),
        ],
    )?;
    assert!(limited(&shared), "{shared:?}");
    let gate = "#[cfg(feature = \"cli\")]\n";
    for (name, root, module, gate, expected) in [
        (
            "gated_module",
            "tests/lib.rs",
            "tests/common/mod.rs",
            gate,
            false,
        ),
        (
            "gated_in_main",
            "tests/it/main.rs",
            "tests/it/common.rs",
            gate,
            false,
        ),
        (
            "declared_in_main",
            "tests/it/main.rs",
            "tests/it/common.rs",
            "",
            true,
        ),
    ] {
        let found = check(
            name,
            &[
                ("src/lib.rs", LIB.to_string()),
                (module, HARNESS.to_string()),
                (root, format!("{gate}mod common;\n{NAMED}")),
            ],
        )?;
        assert_eq!(limited(&found), expected, "{name}: {found:?}");
    }
    Ok(())
}

/// clap and trycmd mount their test modules with a macro.
#[test]
fn a_test_module_mounted_in_a_way_ripr_cannot_read_counts() -> Result<(), String> {
    for (name, root, module, mount) in [
        (
            "automod",
            "tests/it/main.rs",
            "tests/it/add.rs",
            "automod::dir!(\"tests/it\");",
        ),
        (
            "inline",
            "tests/it.rs",
            "tests/cli/add.rs",
            "mod cli { mod add; }",
        ),
        (
            "path",
            "tests/it/main.rs",
            "tests/it/a/x.rs",
            "#[path = \"a/x.rs\"]\nmod y;",
        ),
        (
            "deep_main",
            "tests/it/main.rs",
            "tests/it/b/main.rs",
            "mod b { mod main; }",
        ),
    ] {
        let found = check(
            name,
            &[
                ("src/lib.rs", LIB.to_string()),
                (module, format!("{HARNESS}mod main {{}}\n")),
                (root, format!("{mount}\n{NAMED}")),
            ],
        )?;
        assert!(limited(&found), "{name}: {found:?}");
    }
    Ok(())
}

/// Code in `src/main.rs` that a test starts from its own body gets the same step,
/// but only from a test of this package that is always built.
#[test]
fn a_test_that_starts_the_program_itself_is_the_one_to_read() -> Result<(), String> {
    let body = LIB.split_once("fn double_it").map(|(_, body)| body);
    let main = format!(
        "fn main() {{\n    let y = double_it(2);\n    println!(\"{{y}}\");\n}}\nfn double_it{}",
        body.ok_or("no body")?
    );
    let starts = "#[test]\nfn prints() -> std::io::Result<()> {\n    let out = std::process::Command::new(env!(\"CARGO_BIN_EXE_subject\")).output()?;\n    assert_eq!(out.stdout, b\"6\\n\");\n    Ok(())\n}\n";
    let off = format!("#[cfg(any())]\nmod off {{\n{starts}}}\n");
    for (name, path, text, named) in [
        ("main_body", "tests/run.rs", starts.to_string(), true),
        (
            "main_after_cfg_off",
            "tests/run.rs",
            format!("{}{starts}", off.replace("prints", "never")),
            true,
        ),
        (
            "main_foreign",
            "other/tests/run.rs",
            starts.replace("subject", "other"),
            false,
        ),
        ("main_cfg_off", "tests/run.rs", off.clone(), false),
    ] {
        let found = check(name, &[("src/main.rs", main.clone()), (path, text)])?;
        for finding in &found {
            let step = finding.recommended_next_step.as_deref().ok_or("no step")?;
            let names_test = step.contains("`prints` (tests/run.rs:");
            assert_eq!(names_test, named, "{name}: {step}");
            assert_eq!(
                step.contains("add a co-located test"),
                !named,
                "{name}: {step}"
            );
        }
    }
    Ok(())
}

/// A property macro that names the code is nearer than the program.
#[test]
fn a_property_macro_that_names_the_code_is_not_passed_over() -> Result<(), String> {
    let property = "proptest::proptest! {\n    #[test]\n    fn triples(x in 0u32..9) {\n        assert_eq!(double_it(x), x * 3);\n    }\n}\n";
    let found = check(
        "property",
        &[
            ("src/lib.rs", format!("{LIB}{UNRELATED}{property}")),
            ("tests/lib.rs", format!("{HARNESS}{NAMED}")),
        ],
    )?;
    assert!(!limited(&found), "{found:?}");
    Ok(())
}
