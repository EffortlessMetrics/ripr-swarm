//! #20824: a test that calls the changed method on a value another method
//! returned (`let arg = raw.first(); arg.add(4)`) reaches that method. The
//! returning method's declared type names the receiver.
//!
//! ripr does not read the returned value's fields, so none of these pins is
//! credited: with `n: 0`, `d + self.n` and `d - self.n` agree.
use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const ITEMS: &str = "pub struct Raw {
    pub n: u8,
}
pub struct Arg {
    pub n: u8,
}
impl Raw {
    pub fn new(n: u8) -> Self {
        Raw { n }
    }
    pub fn first(&self) -> Arg {
        Arg { n: self.n }
    }
    pub fn maybe(&self) -> Option<Arg> {
        Some(self.first())
    }
}
impl Arg {
    pub fn add(&self, d: u8) -> u8 {
        d + self.n
    }
}
";
const OLD: &str = "        d + self.n";
const NEW: &str = "        d - self.n";

/// Whether the test's call resolves to the changed method, and the class of
/// the return-value finding.
fn reading(name: &str, items: &str, statements: &str) -> Result<(bool, ExposureClass), String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("method_return_receiver")
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"method_return_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    let source = format!(
        "{ITEMS}{items}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn adds() {{\n{statements}    }}\n}}\n"
    )
    .replacen(OLD, NEW, 1);
    let line = source
        .lines()
        .position(|text| text == NEW)
        .ok_or_else(|| format!("{name}: the changed line is missing"))?
        + 1;
    std::fs::write(root.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{OLD}\n+{NEW}\n"
    );
    std::fs::write(root.join("diff.patch"), diff).map_err(|e| e.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut found = report.findings.iter().filter(|finding| {
        finding.probe.family.as_str() == "return_value" && finding.probe.location.line == line
    });
    match (found.next(), found.next()) {
        (Some(finding), None) => Ok((
            finding
                .related_tests
                .iter()
                .any(|test| test.relation_reason == Some(RelationReason::DirectOwnerCall)),
            finding.class.clone(),
        )),
        _ => Err(format!("{name}: expected one return_value finding")),
    }
}

#[test]
fn a_receiver_another_method_returns_reaches_its_method_without_credit() -> Result<(), String> {
    let holder = "pub struct Holder {
    arg: Arg,
}
impl Holder {
    pub fn arg(&self) -> &Arg {
        &self.arg
    }
}
";
    for (name, items, statements) in [
        (
            "bound",
            "",
            "        let arg = raw.first();\n        assert_eq!(arg.add(4), 5);\n",
        ),
        (
            "chained",
            "",
            "        assert_eq!(raw.first().add(4), 5);\n",
        ),
        (
            "unwrapped",
            "",
            "        let arg = raw.maybe().unwrap();\n        assert_eq!(arg.add(4), 5);\n",
        ),
        (
            "expected",
            "",
            "        let arg = raw.maybe().expect(\"one\");\n        assert_eq!(arg.add(4), 5);\n",
        ),
        (
            "chained_unwrap",
            "",
            "        assert_eq!(raw.maybe().unwrap().add(4), 5);\n",
        ),
        (
            "borrowed",
            holder,
            "        let holder = Holder { arg: raw.first() };\n        let arg = holder.arg();\n        assert_eq!(arg.add(4), 5);\n",
        ),
    ] {
        let statements = format!("        let raw = Raw::new(1);\n{statements}");
        let (reaches, class) = reading(name, items, &statements)?;
        assert!(reaches, "{name}");
        assert_eq!(class, ExposureClass::WeaklyExposed, "{name}");
        // The same test over a zero field passes on both versions.
        let zero = statements
            .replace("new(1)", "new(0)")
            .replace(", 5)", ", 4)");
        let (_, class) = reading(&format!("{name}_zero"), items, &zero)?;
        assert_ne!(class, ExposureClass::Exposed, "{name}_zero");
    }
    Ok(())
}

#[test]
fn a_returned_value_that_may_be_another_type_does_not_reach() -> Result<(), String> {
    // `Other::add` never runs the changed line.
    let other = "#[derive(Clone)]
pub struct Other;
impl Other {
    pub fn add(&self, d: u8) -> u8 {
        d + 1
    }
}
";
    for (name, items, statements) in [
        (
            "rival_type_of_the_name",
            "mod rival {
    pub struct Arg;
    impl Arg {
        pub fn add(&self, d: u8) -> u8 {
            d + 1
        }
    }
    pub struct Holder;
    impl Holder {
        pub fn arg(&self) -> Arg {
            Arg
        }
    }
}
",
            "        let arg = rival::Holder.arg();\n        assert_eq!(arg.add(4), 5);\n",
        ),
        (
            "impl_parameter_of_the_name",
            "pub struct Holder<T>(T);
impl<Arg: Clone> Holder<Arg> {
    pub fn arg(&self) -> Arg {
        self.0.clone()
    }
}
",
            "        let holder = Holder(Other);\n        let arg = holder.arg();\n        assert_eq!(arg.add(4), 5);\n",
        ),
        (
            "shadowed_receiver",
            "impl Other {
    pub fn first(&self) -> Other {
        Other
    }
}
",
            "        let raw = Raw::new(1);\n        assert_eq!(raw.n, 1);\n        {\n            let raw = Other;\n            assert_eq!(raw.first().add(4), 5);\n        }\n",
        ),
    ] {
        let (reaches, class) = reading(name, &format!("{other}{items}"), statements)?;
        assert!(!reaches, "{name}");
        assert_ne!(class, ExposureClass::Exposed, "{name}");
    }
    Ok(())
}
