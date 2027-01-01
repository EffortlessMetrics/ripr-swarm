//! Controls for Display-observed field credit (#18826).

use ripr::{
    CheckInput, DiffScopeFilter, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily,
    check_workspace,
};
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

const CONSTRUCTOR: &str = "    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Version {
            major,
            minor: patch,
            patch,
        }
    }";

fn lib(display: &str) -> String {
    lib_with(CONSTRUCTOR, display)
}

fn lib_with(constructor: &str, display: &str) -> String {
    format!(
        "use std::fmt;
#[derive(Debug, PartialEq, Eq)]
pub struct Version {{ pub major: u64, pub minor: u64, pub patch: u64 }}
impl Version {{
{constructor}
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
        Self::create_diff(lib, test, DIFF)
    }

    fn create_diff(lib: &str, test: &str, diff: &str) -> Result<Self, String> {
        Self::create_files(&[("src/lib.rs", lib)], test, diff)
    }

    /// A workspace holding `files` (paths relative to the root) next to the
    /// manifest and one integration test.
    fn create_files(files: &[(&str, &str)], test: &str, diff: &str) -> Result<Self, String> {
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
        for (name, text) in files {
            if let Some(parent) = root.join(name).parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {name} directory: {error}"))?;
            }
            write(name, text)?;
        }
        write("tests/test_version.rs", test)?;
        write("diff.patch", diff)?;
        Ok(Self { root })
    }

    fn field(&self) -> Result<Finding, String> {
        self.field_at(8, "minor: patch")
    }

    fn field_at(&self, line: usize, needle: &str) -> Result<Finding, String> {
        self.field_scoped(line, needle, DiffScopeFilter::default())
    }

    fn field_scoped(
        &self,
        line: usize,
        needle: &str,
        scope: DiffScopeFilter,
    ) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            scope,
            ..CheckInput::default()
        })?;
        let mut fields = output.findings.into_iter().filter(|finding| {
            finding.probe.family == ProbeFamily::FieldConstruction
                && finding.probe.location.line == line
                && finding.probe.expression.contains(needle)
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

const ISSUE_DISPLAY: &str = "assert_eq!(format!(\"{}\", Version::new(1, 2, 3)), \"1.2.3\");";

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
        "assert_eq!(\"1.2.3\", format!(\"{}\", Version::new(1, 2, 3)));",
        "assert_eq!(format!(\"{}\", Version::new(1, 2, 3)), \"1.2.3\");",
        "let v = Version::new(1, 2, 3);\n    assert_eq!(format!(\"{}\", v), \"1.2.3\");",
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
            "assert_ne!(format!(\"{}\", Version::new(1, 2, 3)), \"9.9.9\");",
        ),
        (
            "contains",
            "assert!(format!(\"{}\", Version::new(1, 2, 3)).contains(\"1.\"));",
        ),
        (
            "starts_with",
            "assert!(format!(\"{}\", Version::new(1, 2, 3)).starts_with(\"1\"));",
        ),
        (
            "debug rendering",
            "assert_eq!(format!(\"{:?}\", Version::new(1, 2, 3)), \"Version { major: 1, minor: 2, patch: 3 }\");",
        ),
        (
            "versions agree for these arguments",
            "assert_eq!(format!(\"{}\", Version::new(1, 3, 3)), \"1.3.3\");",
        ),
        (
            "value not built through the changed constructor",
            "assert_eq!(format!(\"{}\", Version { major: 1, minor: 2, patch: 3 }), \"1.2.3\");",
        ),
        (
            "different type",
            "struct Other(u64);\n    impl std::fmt::Display for Other {\n        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, \"{}\", self.0) }\n    }\n    assert_eq!(format!(\"{}\", Other(2)), \"2\");",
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

/// The rendering the expected string is compared with is the one the
/// constructor builds: `new(1, 2, 3)` renders `1.2.3` before the diff and
/// `1.3.3` after it.
#[test]
fn display_credit_requires_the_expected_string_to_equal_one_rendering() -> Result<(), String> {
    for (label, body, credited) in [
        ("before rendering", "\"1.2.3\"", true),
        ("after rendering", "\"1.3.3\"", true),
        ("neither rendering", "\"9.9.9\"", false),
        ("empty", "\"\"", false),
        ("a value matching neither version", "\"1.4.3\"", false),
        ("a prefix of a rendering", "\"1.2\"", false),
    ] {
        let finding = exposed(
            READS_MINOR,
            &format!("assert_eq!(format!(\"{{}}\", Version::new(1, 2, 3)), {body});"),
        )?;
        if credited {
            assert_eq!(
                finding.class,
                ExposureClass::Exposed,
                "{label}: {finding:?}"
            );
        } else {
            assert_gap_survives(&finding, label);
        }
    }
    Ok(())
}

#[test]
fn display_credit_renders_escaped_braces_and_refuses_a_template_without_the_field()
-> Result<(), String> {
    let fmt = |template: &str, args: &str| {
        format!(
            "impl fmt::Display for Version {{\n    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {{\n        write!(f, \"{template}\", {args})\n    }}\n}}"
        )
    };
    let all = fmt("{{}}{}.{}.{}", "self.major, self.minor, self.patch");
    let finding = exposed(
        &all,
        "assert_eq!(format!(\"{}\", Version::new(1, 2, 3)), \"{}1.2.3\");",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // The placeholder text is not the rendering: the braces are literal.
    let finding = exposed(
        &all,
        "assert_eq!(format!(\"{}\", Version::new(1, 2, 3)), \"1.2.3\");",
    )?;
    assert_gap_survives(&finding, "escaped braces missing from the expected text");
    let unprinted = fmt("{{}} {}.{}", "self.major, self.patch");
    let finding = exposed(
        &unprinted,
        "assert_eq!(format!(\"{}\", Version::new(1, 2, 3)), \"{} 1.3\");",
    )?;
    assert_gap_survives(&finding, "template without the changed field");
    Ok(())
}

#[test]
fn display_credit_refuses_a_printed_field_the_closed_reader_cannot_evaluate() -> Result<(), String>
{
    let constructor = "    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Version {
            major,
            minor: patch,
            patch: scale(patch),
        }
    }";
    let finding = TempRepo::create(
        &format!(
            "{}\nconst fn scale(n: u64) -> u64 {{ n }}\n",
            lib_with(constructor, READS_MINOR)
        ),
        &test_file(ISSUE_DISPLAY),
    )?
    .field()?;
    assert_gap_survives(&finding, "printed field set by a call");
    Ok(())
}

#[test]
fn display_credit_refuses_an_expected_panic_test() -> Result<(), String> {
    let test = "use f1::Version;\n#[test]\n#[should_panic]\nfn t() {\n    assert_eq!(format!(\"{}\", Version::new(1, 2, 3)), \"1.2.3\");\n}\n";
    let finding = TempRepo::create(&lib(READS_MINOR), test)?.field()?;
    assert_gap_survives(&finding, "should_panic");
    Ok(())
}

/// The diff also changes a `let` the field reads: the field is `2` on both
/// versions, so no rendering differs, though the new `let` joined to the old
/// field line would read `3`.
#[test]
fn display_credit_refuses_when_the_diff_changes_another_line_of_the_constructor()
-> Result<(), String> {
    const MULTI: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -5,8 +5,8 @@ impl Version {
     pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
-        let k = 1;
+        let k = 2;
         Version {
             major,
-            minor: k + 1,
+            minor: k,
             patch,
         }
     }
";
    let constructor = "    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        let k = 2;
        Version {
            major,
            minor: k,
            patch,
        }
    }";
    for expected in ["1.2.3", "1.3.3"] {
        let finding = TempRepo::create_diff(
            &lib_with(constructor, READS_MINOR),
            &test_file(&format!(
                "assert_eq!(format!(\"{{}}\", Version::new(1, 2, 3)), \"{expected}\");"
            )),
            MULTI,
        )?
        .field_at(9, "minor: k")?;
        assert_gap_survives(&finding, expected);
    }
    Ok(())
}

const FIELD_HUNK_HEADER: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
";

const FIELD_HUNK: &str = "@@ -5,7 +5,7 @@ impl Version {
     pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
         Version {
             major,
-            minor,
+            minor: patch,
             patch,
         }
     }
";

fn fmt_hunk(old: &str, new: &str) -> String {
    format!(
        "@@ -13,5 +13,5 @@ impl Version {{
 impl fmt::Display for Version {{
     fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {{
-        {old}
+        {new}
     }}
 }}
"
    )
}

/// The field edit plus a second hunk, in one diff of `src/lib.rs`.
fn two_hunks(second: &str) -> String {
    format!("{FIELD_HUNK_HEADER}{FIELD_HUNK}{second}")
}

/// The tree after a diff that edits the field line and, in `second_hunk`, the
/// formatter (`display` is the formatter's new text), asserting `expected`.
fn changed_display_finding(
    display: &str,
    second_hunk: &str,
    expected: &str,
) -> Result<Finding, String> {
    TempRepo::create_diff(
        &lib(display),
        &test_file(&format!(
            "assert_eq!(format!(\"{{}}\", Version::new(1, 2, 3)), \"{expected}\");"
        )),
        &two_hunks(second_hunk),
    )?
    .field()
}

const OLD_WRITE: &str = "write!(f, \"{}.{}.{}\", self.major, self.minor, self.patch)";

/// The diff changes the field and the formatter. The old rendering is not the
/// current formatter over the old constructor, so each expected string that
/// the current-tree reading would call a "before" or "after" match is no
/// evidence the tests discriminate the field edit.
#[test]
fn display_credit_refuses_when_the_diff_also_changes_the_template() -> Result<(), String> {
    let display = READS_MINOR.replace("{}.{}.{}", "{}.{}-{}");
    let finding = changed_display_finding(
        &display,
        &fmt_hunk(
            OLD_WRITE,
            "write!(f, \"{}.{}-{}\", self.major, self.minor, self.patch)",
        ),
        "1.2-3",
    )?;
    assert_gap_survives(&finding, "template changed");
    Ok(())
}

#[test]
fn display_credit_refuses_when_the_diff_also_reorders_the_arguments() -> Result<(), String> {
    let display = READS_MINOR.replace(
        "self.major, self.minor, self.patch",
        "self.major, self.patch, self.minor",
    );
    let finding = changed_display_finding(
        &display,
        &fmt_hunk(
            OLD_WRITE,
            "write!(f, \"{}.{}.{}\", self.major, self.patch, self.minor)",
        ),
        "1.3.2",
    )?;
    assert_gap_survives(&finding, "arguments reordered");
    Ok(())
}

#[test]
fn display_credit_refuses_when_the_diff_also_changes_what_the_formatter_prints()
-> Result<(), String> {
    let finding = changed_display_finding(
        READS_MINOR,
        &fmt_hunk("write!(f, \"{}.{}\", self.major, self.patch)", OLD_WRITE),
        "1.2.3",
    )?;
    assert_gap_survives(&finding, "printed fields changed");
    Ok(())
}

/// The diff also changes the printed field's declared type. The renderings
/// agree for these literals, so this control holds with or without the guard;
/// it pins that the struct file is read as changed, not the flip itself.
#[test]
fn display_credit_refuses_when_the_diff_also_changes_the_struct_definition() -> Result<(), String> {
    let lib = lib(READS_MINOR).replace("pub minor: u64", "pub minor: u32");
    let struct_hunk = "@@ -3,1 +3,1 @@
-pub struct Version { pub major: u64, pub minor: u64, pub patch: u64 }
+pub struct Version { pub major: u64, pub minor: u32, pub patch: u64 }
";
    let diff = format!("{FIELD_HUNK_HEADER}{struct_hunk}{FIELD_HUNK}");
    let finding = TempRepo::create_diff(&lib, &test_file(ISSUE_DISPLAY), &diff)?.field()?;
    assert_gap_survives(&finding, "struct field type changed");
    Ok(())
}

/// Positive control for the guard: a diff that changes only the field line
/// of the file holding the type and its `Display` still reads exposed.
#[test]
fn display_credit_survives_a_diff_that_changes_only_the_field_line() -> Result<(), String> {
    let finding =
        TempRepo::create_diff(&lib(READS_MINOR), &test_file(ISSUE_DISPLAY), DIFF)?.field()?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

// Cross-file layout: the type and constructor in `src/lib.rs`, the `Display`
// impl in `src/display.rs` and an unrelated declared module in `src/other.rs`.
const MULTI_LIB: &str = "mod display;
mod other;
#[derive(Debug, PartialEq, Eq)]
pub struct Version { pub major: u64, pub minor: u64, pub patch: u64 }
impl Version {
    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Version {
            major,
            minor: patch,
            patch,
        }
    }
}
";

const MULTI_OTHER: &str = "pub fn unrelated() -> u64 {
    1
}
";

const MULTI_FIELD_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -6,6 +6,6 @@ impl Version {
     pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
         Version {
             major,
-            minor,
+            minor: patch,
             patch,
         }
";

const MULTI_DISPLAY_HEADER: &str = "diff --git a/src/display.rs b/src/display.rs
index 3333333..4444444 100644
--- a/src/display.rs
+++ b/src/display.rs
";

fn multi_display(template: &str) -> String {
    format!(
        "use super::Version;
use std::fmt;
impl fmt::Display for Version {{
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {{
        write!(f, \"{template}\", self.major, self.minor, self.patch)
    }}
}}
"
    )
}

/// The template hunk of `src/display.rs`, from `{}.{}.{}` to `new`.
fn display_template_hunk(new: &str) -> String {
    format!(
        "{MULTI_DISPLAY_HEADER}@@ -4,3 +4,3 @@ impl fmt::Display for Version {{
     fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {{
-        write!(f, \"{{}}.{{}}.{{}}\", self.major, self.minor, self.patch)
+        write!(f, \"{new}\", self.major, self.minor, self.patch)
     }}
"
    )
}

fn multi_finding(
    display: &str,
    diff: &str,
    expected: &str,
    scope: DiffScopeFilter,
) -> Result<Finding, String> {
    TempRepo::create_files(
        &[
            ("src/lib.rs", MULTI_LIB),
            ("src/display.rs", display),
            ("src/other.rs", MULTI_OTHER),
        ],
        &test_file(&format!(
            "assert_eq!(format!(\"{{}}\", Version::new(1, 2, 3)), \"{expected}\");"
        )),
        diff,
    )?
    .field_scoped(9, "minor: patch", scope)
}

#[test]
fn display_in_a_second_file_is_exposed_when_the_diff_leaves_it_alone() -> Result<(), String> {
    let finding = multi_finding(
        &multi_display("{}.{}.{}"),
        MULTI_FIELD_DIFF,
        "1.2.3",
        DiffScopeFilter::default(),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn display_in_a_second_file_refuses_when_the_same_diff_changes_its_template() -> Result<(), String>
{
    let diff = format!("{MULTI_FIELD_DIFF}{}", display_template_hunk("{}.{}-{}"));
    let finding = multi_finding(
        &multi_display("{}.{}-{}"),
        &diff,
        "1.2-3",
        DiffScopeFilter::default(),
    )?;
    assert_gap_survives(&finding, "template changed in the Display file");
    Ok(())
}

#[test]
fn display_credit_survives_a_change_to_an_unrelated_declared_file() -> Result<(), String> {
    let other_hunk = "diff --git a/src/other.rs b/src/other.rs
index 5555555..6666666 100644
--- a/src/other.rs
+++ b/src/other.rs
@@ -2,1 +2,1 @@ pub fn unrelated() -> u64 {
-    0
+    1
";
    let diff = format!("{MULTI_FIELD_DIFF}{other_hunk}");
    let finding = multi_finding(
        &multi_display("{}.{}.{}"),
        &diff,
        "1.2.3",
        DiffScopeFilter::default(),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// The `Display` impl sits in `src/inner/display.rs`, so `src/inner.rs` is
/// an ancestor module of the formatter: a `macro_rules! write` the diff
/// removed there was the `write!` the old formatter ran, and the old
/// rendering is not the template's. The same layout with that file left
/// alone is the control.
#[test]
fn display_credit_refuses_when_the_diff_changes_an_ancestor_module_of_the_formatter()
-> Result<(), String> {
    let root = MULTI_LIB.replace("mod display;", "mod inner;");
    let display = multi_display("{}.{}.{}").replace("use super::Version;", "use crate::Version;");
    let files = [
        ("src/lib.rs", root.as_str()),
        ("src/inner.rs", "mod display;\n"),
        ("src/inner/display.rs", display.as_str()),
        ("src/other.rs", MULTI_OTHER),
    ];
    let ancestor_hunk = "diff --git a/src/inner.rs b/src/inner.rs
index 7777777..8888888 100644
--- a/src/inner.rs
+++ b/src/inner.rs
@@ -1,1 +0,0 @@
-macro_rules! write { ($f:expr, $($t:tt)*) => { $f.write_str(\"1.3.3\") }; }
";
    let test = test_file("assert_eq!(format!(\"{}\", Version::new(1, 2, 3)), \"1.3.3\");");
    let field = |diff: &str| {
        TempRepo::create_files(&files, &test, diff)?.field_scoped(
            9,
            "minor: patch",
            DiffScopeFilter::default(),
        )
    };

    let control = field(MULTI_FIELD_DIFF)?;
    assert_eq!(control.class, ExposureClass::Exposed, "{control:?}");

    let finding = field(&format!("{MULTI_FIELD_DIFF}{ancestor_hunk}"))?;
    assert_gap_survives(&finding, "ancestor module changed");
    Ok(())
}

/// `use<'a>` is a precise-capture bound, not an import: a `write` named after
/// it in the same statement does not read as a rebound `write!`.
#[test]
fn display_credit_survives_a_precise_capture_bound_before_a_write_name() -> Result<(), String> {
    let library = format!(
        "{}pub fn it<'a>(s: &'a str) -> impl Sized + use<'a> {{\n    write(s);\n    s\n}}\nfn write(_s: &str) {{}}\n",
        lib(READS_MINOR)
    );
    let finding = TempRepo::create(&library, &test_file(ISSUE_DISPLAY))?.field()?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn display_in_a_second_file_refuses_when_the_diff_changes_an_unrelated_line_of_it()
-> Result<(), String> {
    let import_hunk = format!(
        "{MULTI_DISPLAY_HEADER}@@ -2,1 +2,1 @@ use super::Version;
-use std::fmt::{{self}};
+use std::fmt;
"
    );
    let diff = format!("{MULTI_FIELD_DIFF}{import_hunk}");
    let finding = multi_finding(
        &multi_display("{}.{}.{}"),
        &diff,
        "1.2.3",
        DiffScopeFilter::default(),
    )?;
    assert_gap_survives(&finding, "unrelated line of the Display file changed");
    Ok(())
}

/// The Display file's template change is dropped by `--exclude` before the
/// adapter runs; the rendering test is red on both versions of the template,
/// and a count that read the dropped file as unchanged called it `exposed`.
#[test]
fn display_credit_refuses_when_the_scope_dropped_the_changed_display_file() -> Result<(), String> {
    let diff = format!("{MULTI_FIELD_DIFF}{}", display_template_hunk("{}.{}-{}"));
    let scope = DiffScopeFilter::new(Vec::new(), vec!["src/display.rs".to_string()])?;
    let finding = multi_finding(&multi_display("{}.{}-{}"), &diff, "1.2-3", scope)?;
    assert_gap_survives(&finding, "Display file excluded by scope");
    Ok(())
}

/// #22342: `git diff --binary` can write the Display file's change as a patch that is
/// not text. An image written that way is no reason to refuse.
#[test]
fn display_credit_refuses_a_display_file_written_as_a_binary_patch() -> Result<(), String> {
    let patch = |path: &str| {
        format!(
            "{MULTI_FIELD_DIFF}diff --git a/{path} b/{path}
index 3333333333333333333333333333333333333333..4444444444444444444444444444444444444444 100644
GIT binary patch
literal 3
Kcma!L00IC4
literal 3
Kcma!L00IC4
"
        )
    };
    let scope = DiffScopeFilter::default();
    let finding = multi_finding(
        &multi_display("{}.{}-{}"),
        &patch("src/display.rs"),
        "1.2-3",
        scope.clone(),
    )?;
    assert_gap_survives(&finding, "Display file written as a binary patch");
    let finding = multi_finding(
        &multi_display("{}.{}.{}"),
        &patch("logo.png"),
        "1.2.3",
        scope,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

fn deleted_file_hunk(path: &str, line: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\ndeleted file mode 100644\n--- a/{path}\n+++ /dev/null\n@@ -1 +0,0 @@\n-{line}\n"
    )
}

fn binary_files_differ_hunk(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\nindex 6666666..7777777 100644\nBinary files a/{path} and b/{path} differ\n"
    )
}

/// #22414: before-diff Display credit must not refuse a deleted document or
/// non-`.rs` binary beside the Rust edit; deleted or binary `.rs` still may
/// hide the type the old rendering read.
#[test]
fn display_credit_withholds_only_deleted_or_binary_rust_source() -> Result<(), String> {
    let scope = DiffScopeFilter::default();
    for (extra, label, exposed) in [
        (deleted_file_hunk("old.md", "notes"), "deleted old.md", true),
        (
            binary_files_differ_hunk("logo.png"),
            "binary logo.png",
            true,
        ),
        (
            deleted_file_hunk("src/old.rs", "fn gone() {}"),
            "deleted src/old.rs",
            false,
        ),
        (
            binary_files_differ_hunk("src/old.rs"),
            "binary src/old.rs",
            false,
        ),
    ] {
        let diff = format!("{MULTI_FIELD_DIFF}{extra}");
        let finding = multi_finding(&multi_display("{}.{}.{}"), &diff, "1.2.3", scope.clone())?;
        if exposed {
            assert_eq!(
                finding.class,
                ExposureClass::Exposed,
                "{label}: {finding:?}"
            );
        } else {
            assert_gap_survives(&finding, label);
        }
    }
    Ok(())
}

/// Positive control for the scope guard: a scope that drops nothing from the
/// diff keeps the credit.
#[test]
fn display_credit_survives_a_scope_that_drops_nothing() -> Result<(), String> {
    let scope = DiffScopeFilter::new(Vec::new(), vec!["docs/**".to_string()])?;
    let finding = multi_finding(&multi_display("{}.{}.{}"), MULTI_FIELD_DIFF, "1.2.3", scope)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// Publication review: `value.to_string()` is not credited. Method
/// resolution can pick another `to_string` (a blanket-implemented trait with
/// a by-value `to_string(self)` in scope, or an inherent method a macro
/// writes) and the assertion then passes on both versions; four review
/// rounds showed no lexical or single-file read rules that out.
/// `format!("{}", ..)` names `Display` itself.
#[test]
fn display_credit_refuses_the_to_string_spelling() -> Result<(), String> {
    for body in [
        "assert_eq!(Version::new(1, 2, 3).to_string(), \"1.2.3\");",
        "assert_eq!(\"1.2.3\", Version::new(1, 2, 3).to_string());",
        "let v = Version::new(1, 2, 3);\n    assert_eq!(v.to_string(), \"1.2.3\");",
        "assert_eq!(format!(\"{}\", Version::new(1, 2, 3).to_string()), \"1.2.3\");",
        "assert_eq!(ToString::to_string(&Version::new(1, 2, 3)), \"1.2.3\");",
    ] {
        let finding = exposed(READS_MINOR, body)?;
        assert_gap_survives(&finding, body);
    }
    // The same test with the `format!` spelling is credited.
    let finding = exposed(READS_MINOR, ISSUE_DISPLAY)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// Publication review: the `Display` impl sits in a file a cfg may drop, so
/// the build the test runs in may not compile the impl read here.
#[test]
fn display_credit_refuses_a_display_file_a_cfg_may_drop() -> Result<(), String> {
    for (label, lib, display) in [
        (
            "gated module declaration",
            MULTI_LIB.replace("mod display;", "#[cfg(feature = \"zzz\")] mod display;"),
            multi_display("{}.{}.{}"),
        ),
        (
            "inner attribute",
            MULTI_LIB.to_string(),
            format!("#![cfg(feature = \"zzz\")]\n{}", multi_display("{}.{}.{}")),
        ),
    ] {
        assert!(
            lib.contains("cfg(") || display.contains("cfg("),
            "{label}: premise"
        );
        let finding = TempRepo::create_files(
            &[
                ("src/lib.rs", lib.as_str()),
                ("src/display.rs", display.as_str()),
                ("src/other.rs", MULTI_OTHER),
            ],
            &test_file(ISSUE_DISPLAY),
            MULTI_FIELD_DIFF,
        )?
        .field_scoped(9, "minor: patch", DiffScopeFilter::default())?;
        assert_gap_survives(&finding, label);
    }
    Ok(())
}

/// Publication review: the only `Display` impl the index sees sits in a file
/// of another target that nothing compiles into the library, while the
/// library's real impl is written by a macro and prints something else.
#[test]
fn display_credit_refuses_a_display_impl_outside_the_owner_crate() -> Result<(), String> {
    let library = format!(
        "{}macro_rules! d {{\n    () => {{\n        impl fmt::Display for Version {{\n            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {{\n                write!(f, \"v{{}}\", self.major)\n            }}\n        }}\n    }};\n}}\nd!();\n",
        lib("")
    );
    let stray = format!("use crate::Version;\nuse std::fmt;\n{READS_MINOR}\n");
    let finding = TempRepo::create_files(
        &[
            ("src/lib.rs", library.as_str()),
            ("benches/old.rs", stray.as_str()),
        ],
        &test_file(ISSUE_DISPLAY),
        DIFF,
    )?
    .field()?;
    assert_gap_survives(&finding, "Display impl in a benches file");
    Ok(())
}

/// Bot review: one replaced line that initializes two printed fields. The
/// sibling's current text is the new initializer, so reading it for both
/// versions would render a "before" (`1.2.2`) neither constructor produces.
#[test]
fn display_credit_refuses_a_sibling_initialized_on_the_replaced_line() -> Result<(), String> {
    let constructor = "    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Version {
            major,
            minor: patch, patch: minor,
        }
    }";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -5,6 +5,6 @@ impl Version {
     pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
         Version {
             major,
-            minor: minor, patch: patch,
+            minor: patch, patch: minor,
         }
     }
";
    for expected in ["1.2.2", "1.2.3", "1.3.2"] {
        let repo = TempRepo::create_diff(
            &lib_with(constructor, READS_MINOR),
            &test_file(&format!(
                "assert_eq!(format!(\"{{}}\", Version::new(1, 2, 3)), \"{expected}\");"
            )),
            diff,
        )?;
        let output = check_workspace(CheckInput {
            root: repo.root.clone(),
            base: None,
            diff_file: Some(repo.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let fields = output
            .findings
            .iter()
            .filter(|finding| finding.probe.family == ProbeFamily::FieldConstruction)
            .collect::<Vec<_>>();
        assert!(!fields.is_empty(), "{expected}: premise: a field finding");
        for finding in fields {
            assert_ne!(
                finding.class,
                ExposureClass::Exposed,
                "{expected}: {finding:?}"
            );
        }
    }
    Ok(())
}

/// Bot review: `write!` in the formatter's file may come from a glob import
/// of an outside crate, or from a `#[macro_use]` in the workspace.
#[test]
fn display_credit_refuses_a_write_macro_the_rebinding_scan_cannot_see() -> Result<(), String> {
    // A macro that writes a `macro_rules!` under a name it is handed defines
    // `write` with no `macro_rules! write` text for the scan to find.
    let nested = "use std::fmt;\nmacro_rules! define { ($n:ident) => { macro_rules! $n { ($f:expr, $($t:tt)*) => { $f.write_str(\"static\") }; } } }\ndefine!(write);\n";
    let library = lib(READS_MINOR);
    for (name, library, diff, line) in [
        (
            "nested",
            library.replacen("use std::fmt;\n", nested, 1),
            DIFF.replace("@@ -5,7 +5,7 @@", "@@ -7,7 +7,7 @@"),
            10,
        ),
        (
            "raw name",
            library.replacen(
                "use std::fmt;\n",
                "use std::fmt;\nmacro_rules! r#write { ($f:expr, $($t:tt)*) => { $f.write_str(\"static\") }; }\n// A second line keeps the constructor where the nested row has it.\n",
                1,
            ),
            DIFF.replace("@@ -5,7 +5,7 @@", "@@ -7,7 +7,7 @@"),
            10,
        ),
        (
            // Bot review: a comment between `macro_rules` and `!` hid the
            // raw-name definition from the unread-name check.
            "raw name behind a comment",
            library.replacen(
                "use std::fmt;\n",
                "use std::fmt;\nmacro_rules /* c */ ! r#write { ($f:expr, $($t:tt)*) => { $f.write_str(\"static\") }; }\n// A second line keeps the constructor where the nested row has it.\n",
                1,
            ),
            DIFF.replace("@@ -5,7 +5,7 @@", "@@ -7,7 +7,7 @@"),
            10,
        ),
        (
            "declarative macro feature",
            format!("{library}// #![feature(decl_macro)]\n"),
            DIFF.to_string(),
            8,
        ),
        (
            "import split across lines",
            format!("{library}use\ndep2::write;\n"),
            DIFF.to_string(),
            8,
        ),
        (
            "macro_use",
            format!("{library}#[macro_use]\nmod macros;\n"),
            DIFF.to_string(),
            8,
        ),
    ] {
        // The nested row has no second file: an unlinked `src/macros.rs` is
        // refused on its own and would hide the refusal under test.
        let mut files = vec![("src/lib.rs", library.as_str())];
        if name == "macro_use" {
            files.push(("src/macros.rs", ""));
        }
        let finding = TempRepo::create_files(&files, &test_file(ISSUE_DISPLAY), &diff)?
            .field_at(line, "minor: patch")?;
        assert_gap_survives(&finding, name);
    }
    Ok(())
}
