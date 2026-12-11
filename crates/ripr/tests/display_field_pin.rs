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
            &format!("assert_eq!(Version::new(1, 2, 3).to_string(), {body});"),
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
        "assert_eq!(Version::new(1, 2, 3).to_string(), \"{}1.2.3\");",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // The placeholder text is not the rendering: the braces are literal.
    let finding = exposed(
        &all,
        "assert_eq!(Version::new(1, 2, 3).to_string(), \"1.2.3\");",
    )?;
    assert_gap_survives(&finding, "escaped braces missing from the expected text");
    let unprinted = fmt("{{}} {}.{}", "self.major, self.patch");
    let finding = exposed(
        &unprinted,
        "assert_eq!(Version::new(1, 2, 3).to_string(), \"{} 1.3\");",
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
    let test = "use f1::Version;\n#[test]\n#[should_panic]\nfn t() {\n    assert_eq!(Version::new(1, 2, 3).to_string(), \"1.2.3\");\n}\n";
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
                "assert_eq!(Version::new(1, 2, 3).to_string(), \"{expected}\");"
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
            "assert_eq!(Version::new(1, 2, 3).to_string(), \"{expected}\");"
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
            "assert_eq!(Version::new(1, 2, 3).to_string(), \"{expected}\");"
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

/// Positive control for the scope guard: a scope that drops nothing from the
/// diff keeps the credit.
#[test]
fn display_credit_survives_a_scope_that_drops_nothing() -> Result<(), String> {
    let scope = DiffScopeFilter::new(Vec::new(), vec!["docs/**".to_string()])?;
    let finding = multi_finding(&multi_display("{}.{}.{}"), MULTI_FIELD_DIFF, "1.2.3", scope)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// Publication review: a blanket-implemented trait with a by-value
/// `to_string(self)` wins method resolution over `ToString`, so the
/// assertion never reads `Display` and passes on both versions. Such a trait
/// is in scope only through the test file's own imports, items, macros and
/// attributes, so each row changes the test file alone.
#[test]
fn display_credit_refuses_a_to_string_another_trait_may_take_over() -> Result<(), String> {
    const EXT: &str = "pub trait Ext {
    fn to_string(self) -> String;
}
impl<T> Ext for T {
    fn to_string(self) -> String {
        String::from(\"1.2.3\")
    }
}
";
    let test = |head: &str, attribute: &str, before: &str| {
        format!(
            "use f1::Version;\n{head}{attribute}#[test]\nfn t() {{\n    {before}{ISSUE_DISPLAY}\n}}\n"
        )
    };
    let lib_with_ext = format!("{}pub mod ext {{\n{EXT}}}\n", lib(READS_MINOR));
    for (label, head, attribute, before) in [
        ("trait in the test file", EXT, "", ""),
        (
            "named import of another item",
            "use f1::ext::Ext;\n",
            "",
            "",
        ),
        ("outside import", "use dep2::Ext;\n", "", ""),
        ("brace-led import", "use{dep2::Ext};\n", "", ""),
        ("colon-led import", "use::dep2::Ext;\n", "", ""),
        ("glob import", "use f1::ext::*;\n", "", ""),
        (
            "group import",
            "use f1::{ext::Ext, Version as V};\n",
            "",
            "",
        ),
        ("underscore import", "use f1::ext::Ext as _;\n", "", ""),
        (
            "module of the test crate",
            "mod common;\nuse common::Ext;\n",
            "",
            "",
        ),
        (
            "extern crate",
            "#[macro_use]\nextern  crate dep6;\n",
            "",
            "",
        ),
        ("unknown macro at item position", "mk_ext!();\n", "", ""),
        ("macro by path", "dep6 :: mk_ext!();\n", "", ""),
        (
            "macro declared here",
            "macro_rules! mk { () => {}; }\n",
            "",
            "",
        ),
        (
            "macro inside assertion arguments",
            "",
            "",
            "assert!({ mk_ext!(); true });\n    ",
        ),
        (
            "import inside assertion arguments",
            "",
            "",
            "assert!({ use dep2::Ext as _; true });\n    ",
        ),
        ("unknown statement macro", "", "", "mk_ext!();\n    "),
        (
            "attribute by path",
            "#[dep2::with_ext]\nstruct Marker;\n",
            "",
            "",
        ),
        ("unknown attribute", "#[with_ext]\nstruct Marker;\n", "", ""),
        (
            "conditional attribute",
            "#[cfg_attr(all(), with_ext)]\nstruct Marker;\n",
            "",
            "",
        ),
        (
            "unknown derive",
            "#[derive(WithExt)]\nstruct Marker;\n",
            "",
            "",
        ),
        (
            "second import of the type name",
            "use f1::ext::Version;\n",
            "",
            "",
        ),
        (
            "qualified use of the type",
            "",
            "",
            "let _ = f1::Version::new(0, 0, 0);\n    ",
        ),
    ] {
        let finding = TempRepo::create(&lib_with_ext, &test(head, attribute, before))?.field()?;
        assert_gap_survives(&finding, label);
    }

    // What cannot bring a trait into the test's scope keeps the credit:
    // standard-library imports, plain attributes, derives and macros in the
    // test file, and anything the library does without the test naming it.
    for (label, head, attribute, before) in [
        (
            "library holds the trait, test does not import it",
            "",
            "",
            "",
        ),
        (
            "standard imports",
            "use std::string::ToString;\nuse core::fmt::{self, Debug as D};\n",
            "",
            "",
        ),
        ("plain attribute", "", "#[allow(clippy::all)]\n", ""),
        (
            "plain derive",
            "#[derive(Debug, Clone, PartialEq)]\nstruct Marker;\n",
            "",
            "",
        ),
        (
            "plain macros",
            "",
            "",
            "assert!(vec![format!(\"{}\", 7)].len() != 0);\n    let _ = 7.to_string();\n    ",
        ),
    ] {
        let finding = TempRepo::create(&lib_with_ext, &test(head, attribute, before))?.field()?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {finding:?}"
        );
    }
    let outside_in_lib = format!(
        "{}#[doc(hidden)] pub use dep2::Ext;\n#[macro_use]\nextern crate dep6;\n",
        lib(READS_MINOR)
    );
    let finding = TempRepo::create(&outside_in_lib, &test_file(ISSUE_DISPLAY))?.field()?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");

    // An inline test module reaches its own file through `use super::*`:
    // the file's plain items keep the credit, an outside import in it does not.
    let inline = "#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn t() {\n        assert_eq!(Version::new(1, 2, 3).to_string(), \"1.2.3\");\n    }\n}\n";
    let unrelated = "#[test]\nfn unrelated() {}\n";
    let finding = TempRepo::create(&format!("{}{inline}", lib(READS_MINOR)), unrelated)?.field()?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    let finding = TempRepo::create(
        &format!("{}pub use dep2::Ext;\n{inline}", lib(READS_MINOR)),
        unrelated,
    )?
    .field()?;
    assert_gap_survives(&finding, "inline module beside an outside import");

    // `format!("{}", ..)` names `Display` itself: an outside import beside it
    // changes nothing.
    let formatted = "use f1::Version;\nuse dep2::Ext;\n#[test]\nfn t() {\n    assert_eq!(format!(\"{}\", Version::new(1, 2, 3)), \"1.2.3\");\n}\n";
    let finding = TempRepo::create(&lib(READS_MINOR), formatted)?.field()?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");

    // A dependency keyed `core` is not the sysroot crate: an import rooted
    // there may name an outside trait. The same import with no such key
    // reads the sysroot and keeps the credit (the "standard imports" row).
    let core_import = "use f1::Version;\nuse core::fmt::Debug;\n#[test]\nfn t() {\n    assert_eq!(Version::new(1, 2, 3).to_string(), \"1.2.3\");\n}\n";
    let renamed = "[package]\nname = \"f1\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\ncore = { package = \"dep2\", path = \"../dep2\" }\n\n[workspace]\n";
    let library = lib(READS_MINOR);
    let finding = TempRepo::create_files(
        &[("Cargo.toml", renamed), ("src/lib.rs", library.as_str())],
        core_import,
        DIFF,
    )?
    .field()?;
    assert_gap_survives(&finding, "dependency keyed core");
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
