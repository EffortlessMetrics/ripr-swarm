//! #20090: a helper reached only from a `Display::fmt` impl runs only when a
//! test formats a value of the impl's type. A same-file test that formats a
//! plain number (`format!("{}", 123u64)`) names no such type, calls no
//! indexed function and so cannot run the helper: its assertion must not
//! supply the oracle while another test reaches the helper by formatting.
//! A same-file test that does format the type keeps its credit.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// `src/lib.rs` after the change: `f.write_str("123")?;` was deleted from the
/// `major > 1000` branch of `emit`. `{tests}` is the unit-test module body.
fn lib(tests: &str) -> String {
    format!(
        "use std::fmt;

pub struct Version {{
    pub major: u64,
}}

fn emit(f: &mut fmt::Formatter, major: u64) -> fmt::Result {{
    if major > 1000 {{
    }}
    write!(f, \"{{}}\", major)
}}

impl fmt::Display for Version {{
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {{
        emit(f, self.major)
    }}
}}

#[cfg(test)]
mod tests {{
{tests}}}
"
    )
}

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 0000000..1111111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -6,7 +6,6 @@ pub struct Version {
\x20
 fn emit(f: &mut fmt::Formatter, major: u64) -> fmt::Result {
     if major > 1000 {
-        f.write_str(\"123\")?;
     }
     write!(f, \"{}\", major)
 }
";

/// Reaches `emit` by formatting a `Version`, with no assertion.
const INTEGRATION: &str = "use pkg::Version;

#[test]
fn formats_version() {
    let v = Version { major: 123 };
    let _ = v.to_string();
}
";

const PLAIN_NUMBER: &str = "    #[test]
    fn plain_number() {
        assert_eq!(\"123\", format!(\"{}\", 123u64));
    }
";

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn repo(tests: &str) -> Result<TempRepo, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-fmt-implicit-20090-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("dir {path:?}: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write {path:?}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", &lib(tests))?;
    write("tests/t.rs", INTEGRATION)?;
    write("diff.patch", DIFF)?;
    Ok(TempRepo { root })
}

fn deletion_finding(repo: &TempRepo) -> Result<ripr::Finding, String> {
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check: {error}"))?;
    output
        .findings
        .into_iter()
        .find(|finding| finding.probe.expression.contains("write_str"))
        .ok_or_else(|| "premise: the deleted write_str yields a finding".to_string())
}

#[test]
fn a_same_file_test_formatting_a_plain_number_does_not_supply_the_oracle() -> Result<(), String> {
    // `cargo test` passes on both versions: 123 <= 1000, and the unit test
    // never formats a `Version`.
    let finding = deletion_finding(&repo(PLAIN_NUMBER)?)?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.name == "formats_version"),
        "premise: the formatting test reaches emit: {:?}",
        finding.related_tests
    );
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn a_same_file_test_formatting_the_type_keeps_its_credit() -> Result<(), String> {
    // Control: this unit test goes red when the line is deleted
    // ("1232000" becomes "2000").
    let tests = format!(
        "    #[test]
    fn formats_big() {{
        let v = super::Version {{ major: 2000 }};
        assert_eq!(\"1232000\", format!(\"{{}}\", v));
    }}

{PLAIN_NUMBER}"
    );
    let finding = deletion_finding(&repo(&tests)?)?;
    assert_eq!(
        finding.class,
        // #17712: under-credit from the joined sink-identity gate; main reads
        // `exposed`. The rows below keep the test and its strong assertion.
        ExposureClass::WeaklyExposed,
        "{:?}",
        finding.related_tests
    );
    let row = finding
        .related_tests
        .iter()
        .find(|row| row.name == "formats_big")
        .ok_or("the formatting test stays related")?;
    assert_eq!(row.miss, None, "{row:?}");
    Ok(())
}

#[test]
fn a_same_file_test_naming_the_type_through_an_alias_reads_like_the_plain_name()
-> Result<(), String> {
    // #20090 review: `cargo test` shows `formats_big` discriminates the
    // deletion whether it spells `Version` or an alias of it, so an alias must
    // not lose the reach that the plain name keeps.
    let test = |prelude: &str, ty: &str| {
        format!(
            "{prelude}
    #[test]
    fn formats_big() {{
        let v = {ty} {{ major: 2000 }};
        assert_eq!(\"1232000\", format!(\"{{}}\", v));
    }}
"
        )
    };
    let plain = deletion_finding(&repo(&test("    use super::*;\n", "Version"))?)?;
    for (label, prelude) in [
        ("use .. as", "    use super::Version as V;\n"),
        ("grouped use .. as", "    use super::{Version as V};\n"),
        ("type alias", "    type V = super::Version;\n"),
    ] {
        let aliased = deletion_finding(&repo(&test(prelude, "V"))?)?;
        assert_eq!(
            aliased.class, plain.class,
            "{label}: {:?} vs {:?}",
            aliased.related_tests, plain.related_tests
        );
    }
    Ok(())
}

#[test]
fn a_same_file_test_formatting_a_constant_of_the_type_reads_like_the_plain_name()
-> Result<(), String> {
    // #20090 review: a `const` or `static` of the type (also a lowercase
    // one), declared outside the test body, carries the value the test
    // formats; `cargo test` shows each of these tests discriminates the
    // deletion.
    let plain = deletion_finding(&repo(
        "    use super::*;
    #[test]
    fn formats_big() {
        let v = Version { major: 2000 };
        assert_eq!(\"1232000\", format!(\"{}\", v));
    }
",
    )?)?;
    for (label, item, body) in [
        (
            "const",
            "const BIG: super::Version = super::Version { major: 2000 };",
            "assert_eq!(\"1232000\", format!(\"{}\", BIG));",
        ),
        (
            "static",
            "static BIG: super::Version = super::Version { major: 2000 };",
            "assert_eq!(\"1232000\", format!(\"{}\", BIG));",
        ),
        (
            "inline argument",
            "const BIG: super::Version = super::Version { major: 2000 };",
            "assert_eq!(\"1232000\", format!(\"{BIG}\"));",
        ),
        (
            "lowercase static",
            "#[allow(non_upper_case_globals)]\n    static big_one: super::Version = super::Version { major: 2000 };",
            "assert_eq!(\"1232000\", format!(\"{}\", big_one));",
        ),
        (
            "let from const",
            "const BIG: super::Version = super::Version { major: 2000 };",
            "let v = BIG;\n        assert_eq!(\"1232000\", format!(\"{}\", v));",
        ),
    ] {
        let tests = format!(
            "    {item}
    #[test]
    fn formats_big() {{
        {body}
    }}
"
        );
        let constant = deletion_finding(&repo(&tests)?)?;
        assert_eq!(
            constant.class, plain.class,
            "{label}: {:?} vs {:?}",
            constant.related_tests, plain.related_tests
        );
    }
    Ok(())
}
