//! Controls for Display-observed field credit (#18826).

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -5,7 +5,7 @@ impl Version {
     pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
         Version {
             major,
-            minor,
+            minor: patch,
             patch,
         }
     }
";

fn lib(display: &str) -> String {
    format!(
        "use std::fmt;
#[derive(Debug, PartialEq, Eq)]
pub struct Version {{ pub major: u64, pub minor: u64, pub patch: u64 }}
impl Version {{
    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {{
        Version {{
            major,
            minor: patch,
            patch,
        }}
    }}
}}
{display}
"
    )
}

const READS_MINOR: &str = "impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, \"{}.{}.{}\", self.major, self.minor, self.patch)
    }
}";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-display-field-pin-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .and_then(|()| std::fs::create_dir_all(root.join("tests")))
            .map_err(|error| format!("create directories failed: {error}"))?;
        let write = |name: &str, text: &str| {
            std::fs::write(root.join(name), text).map_err(|error| format!("write {name}: {error}"))
        };
        write(
            "Cargo.toml",
            "[package]\nname = \"f1\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        write("src/lib.rs", lib)?;
        write("tests/test_version.rs", test)?;
        write("diff.patch", DIFF)?;
        Ok(Self { root })
    }

    fn field(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut fields = output.findings.into_iter().filter(|finding| {
            finding.probe.family == ProbeFamily::FieldConstruction
                && finding.probe.location.line == 8
                && finding.probe.expression.contains("minor: patch")
        });
        match (fields.next(), fields.next()) {
            (Some(finding), None) => Ok(finding),
            other => Err(format!("premise: exactly one field finding, got {other:?}")),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const ISSUE_DISPLAY: &str = "assert_eq!(Version::new(1, 2, 3).to_string(), \"1.2.3\");";

fn test_file(body: &str) -> String {
    format!("use f1::Version;\n#[test]\nfn t() {{\n    {body}\n}}\n")
}

fn exposed(display: &str, body: &str) -> Result<Finding, String> {
    TempRepo::create(&lib(display), &test_file(body))?.field()
}

fn assert_gap_survives(finding: &Finding, label: &str) {
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "{label}: {finding:?}"
    );
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| format!("{:?}", fact.flow_sink).contains("StructField")),
        "{label}: the struct-field gap must survive: {finding:?}"
    );
}

#[test]
fn exact_display_string_of_the_built_value_is_exposed() -> Result<(), String> {
    for body in [
        ISSUE_DISPLAY,
        "assert_eq!(\"1.2.3\", Version::new(1, 2, 3).to_string());",
        "assert_eq!(format!(\"{}\", Version::new(1, 2, 3)), \"1.2.3\");",
        "let v = Version::new(1, 2, 3);\n    assert_eq!(v.to_string(), \"1.2.3\");",
    ] {
        let finding = exposed(READS_MINOR, body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}: {finding:?}");
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{body}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn display_credit_refuses_formatters_that_do_not_print_the_field_by_value() -> Result<(), String> {
    let fmt = |body: &str| {
        format!(
            "impl fmt::Display for Version {{\n    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {{\n        {body}\n    }}\n}}"
        )
    };
    for (label, display) in [
        (
            "does not read the field",
            fmt("write!(f, \"{}.{}\", self.major, self.patch)"),
        ),
        (
            "conditional read",
            fmt(
                "if self.major > 0 { write!(f, \"{}.{}\", self.major, self.minor) } else { write!(f, \"{}\", self.major) }",
            ),
        ),
        ("delegated", fmt("write!(f, \"{}\", render(self))")),
        (
            "width flag",
            fmt("write!(f, \"{}.{:>3}\", self.major, self.minor)"),
        ),
        (
            "field through an expression",
            fmt("write!(f, \"{}.{}\", self.major, self.minor % 10)"),
        ),
        (
            "extra statement",
            fmt("let _ = 1; write!(f, \"{}.{}\", self.major, self.minor)"),
        ),
        (
            "debug placeholder",
            fmt("write!(f, \"{}.{:?}\", self.major, self.minor)"),
        ),
    ] {
        let display = format!("{display}\nfn render(v: &Version) -> u64 {{ v.minor }}");
        let finding = exposed(&display, ISSUE_DISPLAY)?;
        assert_gap_survives(&finding, label);
    }
    Ok(())
}

#[test]
fn display_credit_refuses_weak_or_unrelated_test_shapes() -> Result<(), String> {
    for (label, body) in [
        (
            "assert_ne",
            "assert_ne!(Version::new(1, 2, 3).to_string(), \"9.9.9\");",
        ),
        (
            "contains",
            "assert!(Version::new(1, 2, 3).to_string().contains(\"1.\"));",
        ),
        (
            "starts_with",
            "assert!(Version::new(1, 2, 3).to_string().starts_with(\"1\"));",
        ),
        (
            "debug rendering",
            "assert_eq!(format!(\"{:?}\", Version::new(1, 2, 3)), \"Version { major: 1, minor: 2, patch: 3 }\");",
        ),
        (
            "versions agree for these arguments",
            "assert_eq!(Version::new(1, 3, 3).to_string(), \"1.3.3\");",
        ),
        (
            "value not built through the changed constructor",
            "assert_eq!(Version { major: 1, minor: 2, patch: 3 }.to_string(), \"1.2.3\");",
        ),
        (
            "different type",
            "struct Other(u64);\n    impl std::fmt::Display for Other {\n        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, \"{}\", self.0) }\n    }\n    assert_eq!(Other(2).to_string(), \"2\");",
        ),
    ] {
        let finding = exposed(READS_MINOR, body)?;
        assert_gap_survives(&finding, label);
    }
    Ok(())
}

#[test]
fn display_credit_refuses_a_second_display_impl_of_the_type() -> Result<(), String> {
    let twice = format!(
        "{READS_MINOR}\nmod other {{\n    use std::fmt;\n    pub struct Version;\n    impl fmt::Display for Version {{\n        fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {{ write!(f, \"x\") }}\n    }}\n}}"
    );
    let finding = exposed(&twice, ISSUE_DISPLAY)?;
    assert_gap_survives(&finding, "ambiguous type name");
    Ok(())
}
