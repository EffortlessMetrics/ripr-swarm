//! #17810 / RIPR-SPEC-0158: a receiver constructor that provably stores the
//! boundary reaches `fn is_zero(&self) -> bool { self.0 == 0 }`, so the
//! predicate finding is exposed; a constructor that transforms the argument,
//! or tests that use only non-boundary receivers, stay weak.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"receiver_boundary\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

const POS_SRC: &str = r####"pub struct ByteSize(pub u64);
impl ByteSize {
    pub const fn b(b: u64) -> Self { Self(b) }
    pub const fn kib(size: u64) -> Self { Self(size * 1024) }
    pub const fn as_u64(&self) -> u64 { self.0 }
}
impl ByteSize {
    pub const fn is_zero(&self) -> bool { self.0 == 0 }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        assert!(ByteSize::b(0).is_zero());
        assert!(!ByteSize::b(1).is_zero());
        assert!(!ByteSize::kib(1).is_zero());
    }
}
"####;
const POS_DIFF: &str = r####"diff --git a/src/lib.rs b/src/lib.rs
index 26cf769..4711254 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -4,3 +4,16 @@ impl ByteSize {
     pub const fn kib(size: u64) -> Self { Self(size * 1024) }
     pub const fn as_u64(&self) -> u64 { self.0 }
 }
+impl ByteSize {
+    pub const fn is_zero(&self) -> bool { self.0 == 0 }
+}
+#[cfg(test)]
+mod tests {
+    use super::*;
+    #[test]
+    fn t() {
+        assert!(ByteSize::b(0).is_zero());
+        assert!(!ByteSize::b(1).is_zero());
+        assert!(!ByteSize::kib(1).is_zero());
+    }
+}
"####;
const TUPLE_SRC: &str = r####"pub struct ByteSize(pub u64);
impl ByteSize {
    pub const fn b(b: u64) -> Self { Self(b) }
    pub const fn kib(size: u64) -> Self { Self(size * 1024) }
    pub const fn as_u64(&self) -> u64 { self.0 }
}
impl ByteSize {
    pub const fn is_zero(&self) -> bool { self.0 == 0 }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        assert!(ByteSize(0).is_zero());
        assert!(!ByteSize(1).is_zero());
    }
}
"####;
const TUPLE_DIFF: &str = r####"diff --git a/src/lib.rs b/src/lib.rs
index 26cf769..5f6ade7 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -4,3 +4,15 @@ impl ByteSize {
     pub const fn kib(size: u64) -> Self { Self(size * 1024) }
     pub const fn as_u64(&self) -> u64 { self.0 }
 }
+impl ByteSize {
+    pub const fn is_zero(&self) -> bool { self.0 == 0 }
+}
+#[cfg(test)]
+mod tests {
+    use super::*;
+    #[test]
+    fn t() {
+        assert!(ByteSize(0).is_zero());
+        assert!(!ByteSize(1).is_zero());
+    }
+}
"####;
const CTL_NONZERO_SRC: &str = r####"pub struct ByteSize(pub u64);
impl ByteSize {
    pub const fn b(b: u64) -> Self { Self(b) }
    pub const fn kib(size: u64) -> Self { Self(size * 1024) }
    pub const fn as_u64(&self) -> u64 { self.0 }
}
impl ByteSize {
    pub const fn is_zero(&self) -> bool { self.0 == 0 }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        assert!(!ByteSize::b(1).is_zero());
        assert!(!ByteSize::kib(1).is_zero());
    }
}
"####;
const CTL_NONZERO_DIFF: &str = r####"diff --git a/src/lib.rs b/src/lib.rs
index 26cf769..b53da7e 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -4,3 +4,15 @@ impl ByteSize {
     pub const fn kib(size: u64) -> Self { Self(size * 1024) }
     pub const fn as_u64(&self) -> u64 { self.0 }
 }
+impl ByteSize {
+    pub const fn is_zero(&self) -> bool { self.0 == 0 }
+}
+#[cfg(test)]
+mod tests {
+    use super::*;
+    #[test]
+    fn t() {
+        assert!(!ByteSize::b(1).is_zero());
+        assert!(!ByteSize::kib(1).is_zero());
+    }
+}
"####;
const CTL_TRANSFORM_SRC: &str = r####"pub struct ByteSize(pub u64);
impl ByteSize {
    pub const fn b(b: u64) -> Self { Self(b * 1024) }
    pub const fn kib(size: u64) -> Self { Self(size * 1024) }
    pub const fn as_u64(&self) -> u64 { self.0 }
}
impl ByteSize {
    pub const fn is_zero(&self) -> bool { self.0 == 0 }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
                assert!(!ByteSize::b(1).is_zero());
    }
}
"####;
const CTL_TRANSFORM_DIFF: &str = r####"diff --git a/src/lib.rs b/src/lib.rs
index a5dc47d..a9b6d41 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -4,3 +4,14 @@ impl ByteSize {
     pub const fn kib(size: u64) -> Self { Self(size * 1024) }
     pub const fn as_u64(&self) -> u64 { self.0 }
 }
+impl ByteSize {
+    pub const fn is_zero(&self) -> bool { self.0 == 0 }
+}
+#[cfg(test)]
+mod tests {
+    use super::*;
+    #[test]
+    fn t() {
+                assert!(!ByteSize::b(1).is_zero());
+    }
+}
"####;

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-receiver-boundary-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn predicate_finding(source: &str, diff: &str) -> Result<Value, String> {
    predicate_finding_with(source, diff, None)
}

/// As [`predicate_finding`], with an optional integration test file written
/// to `tests/t.rs` (#19131).
fn predicate_finding_with(
    source: &str,
    diff: &str,
    integration_test: Option<&str>,
) -> Result<Value, String> {
    let mut files = vec![("src/lib.rs", source)];
    files.extend(integration_test.map(|test| ("tests/t.rs", test)));
    predicate_finding_in(&files, diff)
}

/// The predicate finding of a crate that holds `files`.
fn predicate_finding_in(files: &[(&str, &str)], diff: &str) -> Result<Value, String> {
    let findings = predicate_findings_in(files, diff)?;
    let first = findings.into_iter().next();
    first.ok_or_else(|| "no predicate finding".to_string())
}

fn predicate_findings_in(files: &[(&str, &str)], diff: &str) -> Result<Vec<Value>, String> {
    let scratch = Scratch::create()?;
    std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    for (path, text) in files {
        std::fs::write(scratch.0.join(path), text).map_err(|error| error.to_string())?;
    }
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
    Ok(findings
        .iter()
        .filter(|finding| finding["probe"]["family"] == "predicate")
        .cloned()
        .collect())
}

fn assert_exposed(source: &str, diff: &str) -> Result<(), String> {
    let finding = predicate_finding(source, diff)?;
    assert_eq!(
        finding["ripr"]["infect"]["state"].as_str(),
        Some("yes"),
        "{finding}"
    );
    assert_eq!(
        finding["classification"].as_str(),
        Some("exposed"),
        "{finding}"
    );
    Ok(())
}

fn assert_infection_weak(source: &str, diff: &str) -> Result<(), String> {
    let finding = predicate_finding(source, diff)?;
    assert_eq!(
        finding["ripr"]["infect"]["state"].as_str(),
        Some("weak"),
        "{finding}"
    );
    assert_ne!(
        finding["classification"].as_str(),
        Some("exposed"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn a_constructor_that_stores_zero_unchanged_exposes_the_receiver_predicate() -> Result<(), String> {
    assert_exposed(POS_SRC, POS_DIFF)
}

#[test]
fn a_tuple_struct_literal_receiver_exposes_the_receiver_predicate() -> Result<(), String> {
    assert_exposed(TUPLE_SRC, TUPLE_DIFF)
}

#[test]
fn tests_with_only_nonzero_receivers_stay_weak() -> Result<(), String> {
    assert_infection_weak(CTL_NONZERO_SRC, CTL_NONZERO_DIFF)
}

#[test]
fn a_transforming_constructor_given_a_nonzero_argument_stays_weak() -> Result<(), String> {
    assert_infection_weak(CTL_TRANSFORM_SRC, CTL_TRANSFORM_DIFF)
}

/// Builds a source whose appended lines (owner impl plus test module) are the
/// whole diff, with `ctor` as the body of `ByteSize::b` and `test_lines` as the
/// test body.
fn built_case(ctor: &str, test_lines: &str) -> (String, String) {
    let base = format!(
        "pub struct ByteSize(pub u64);\nimpl ByteSize {{\n    pub const fn b(b: u64) -> Self {{ {ctor} }}\n    pub const fn kib(size: u64) -> Self {{ Self(size * 1024) }}\n    pub const fn as_u64(&self) -> u64 {{ self.0 }}\n}}\n"
    );
    let added = format!(
        "impl ByteSize {{\n    pub const fn is_zero(&self) -> bool {{ self.0 == 0 }}\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n{test_lines}\n    }}\n}}\n"
    );
    let context: Vec<&str> = base.lines().skip(3).collect();
    let added_count = added.lines().count();
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4,3 +4,{} @@\n",
        3 + added_count
    );
    for line in context {
        diff.push_str(&format!(" {line}\n"));
    }
    for line in added.lines() {
        diff.push_str(&format!("+{line}\n"));
    }
    (format!("{base}{added}"), diff)
}

fn built_exposed(ctor: &str, test_lines: &str) -> Result<(), String> {
    let (source, diff) = built_case(ctor, test_lines);
    assert_exposed(&source, &diff)
}

fn built_weak(ctor: &str, test_lines: &str) -> Result<(), String> {
    let (source, diff) = built_case(ctor, test_lines);
    let finding = predicate_finding(&source, &diff)?;
    assert_ne!(
        finding["classification"].as_str(),
        Some("exposed"),
        "{finding}"
    );
    Ok(())
}

const ZERO: &str = "        assert!(ByteSize::b(0).is_zero());";

#[test]
fn a_constructor_storing_the_argument_times_a_factor_credits_a_zero_argument() -> Result<(), String>
{
    // `b(0)` stores `0 * 1024` = 0: the evaluated stored value is the boundary.
    built_exposed("Self(b * 1024)", ZERO)
}

#[test]
fn a_field_mutated_after_construction_stays_weak() -> Result<(), String> {
    built_exposed("Self(b)", ZERO)?;
    built_weak(
        "Self(b)",
        "        let mut s = ByteSize::b(0);\n        s.0 = 5;\n        assert!(s.is_zero());",
    )
}

#[test]
fn a_clamping_constructor_stays_weak() -> Result<(), String> {
    built_exposed("Self(b)", ZERO)?;
    built_weak("Self(if b == 0 { 1 } else { b })", ZERO)
}

#[test]
fn a_cloned_receiver_stays_weak() -> Result<(), String> {
    built_exposed("Self(b)", ZERO)?;
    built_weak(
        "Self(b)",
        "        assert!(ByteSize::b(0).clone().is_zero());",
    )
}

#[test]
fn a_disjunction_that_makes_the_assertion_vacuous_stays_weak() -> Result<(), String> {
    built_exposed("Self(b)", ZERO)?;
    built_weak(
        "Self(b)",
        "        assert!(ByteSize::b(0).is_zero() || true);",
    )
}

#[test]
fn two_assertions_on_one_line_stay_weak() -> Result<(), String> {
    built_exposed("Self(b)", ZERO)?;
    built_weak(
        "Self(b)",
        "        assert!(ByteSize::b(0).is_zero()); assert!(!ByteSize::b(1).is_zero());",
    )
}

/// #9637: a source whose only changed line is the body of
/// `fn is_at_least_kib(&self) -> bool`, from `before` to `after`, with
/// `declaration` as the file's first line and `test_lines` as the test body.
fn threshold_case(
    declaration: &str,
    before: &str,
    after: &str,
    test_lines: &str,
) -> (String, String) {
    let kib = "    pub const fn kib(size: u64) -> Self { Self(size * 1024) }";
    let owner =
        |body: &str| format!("    pub const fn is_at_least_kib(&self) -> bool {{ {body} }}");
    let source = format!(
        "{declaration}\npub struct ByteSize(pub u64);\nimpl ByteSize {{\n    pub const fn b(b: u64) -> Self {{ Self(b) }}\n{kib}\n{}\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n{test_lines}\n    }}\n}}\n",
        owner(after)
    );
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,3 +5,3 @@\n {kib}\n-{}\n+{}\n }}\n",
        owner(before),
        owner(after)
    );
    (source, diff)
}

fn threshold_class(
    declaration: &str,
    before: &str,
    after: &str,
    test_lines: &str,
) -> Result<String, String> {
    let (source, diff) = threshold_case(declaration, before, after, test_lines);
    let finding = predicate_finding(&source, &diff)?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no classification: {finding}"))
}

const KIB_CONST: &str = "pub const KIB: u64 = 1_024;";
const BOTH_SIDES_OF_KIB: &str = "        assert!(!ByteSize::b(1023).is_at_least_kib());\n        assert!(ByteSize::b(1024).is_at_least_kib());";

#[test]
fn receivers_on_both_sides_of_a_file_constant_expose_the_relational_predicate() -> Result<(), String>
{
    // The #9637 `bytesize` case: `b(1024)` stores exactly `KIB`.
    assert_eq!(
        threshold_class(
            KIB_CONST,
            "self.0 > KIB",
            "self.0 >= KIB",
            BOTH_SIDES_OF_KIB
        )?,
        "exposed"
    );
    // The same edit against the literal, and against the reversed spelling.
    assert_eq!(
        threshold_class(
            KIB_CONST,
            "self.0 > 1024",
            "self.0 >= 1024",
            BOTH_SIDES_OF_KIB
        )?,
        "exposed"
    );
    assert_eq!(
        threshold_class(
            KIB_CONST,
            "KIB < self.0",
            "KIB <= self.0",
            BOTH_SIDES_OF_KIB
        )?,
        "exposed"
    );
    Ok(())
}

#[test]
fn receivers_beside_the_file_constant_do_not_expose_the_relational_predicate() -> Result<(), String>
{
    // `cargo test` passes before and after this edit: neither receiver is 1024.
    let class = threshold_class(
        KIB_CONST,
        "self.0 > KIB",
        "self.0 >= KIB",
        "        assert!(!ByteSize::b(1023).is_at_least_kib());\n        assert!(ByteSize::b(2048).is_at_least_kib());",
    )?;
    assert_ne!(class, "exposed");
    Ok(())
}

#[test]
fn an_edit_both_versions_answer_alike_at_the_constant_is_not_exposed_by_it() -> Result<(), String> {
    // `>=` to `==`: 1023 is false and 1024 is true under both, so the tests
    // pass before and after.
    assert_ne!(
        threshold_class(
            KIB_CONST,
            "self.0 >= KIB",
            "self.0 == KIB",
            BOTH_SIDES_OF_KIB
        )?,
        "exposed"
    );
    // `>` to `<` differs at 1023, not at the boundary this reader credits.
    assert_ne!(
        threshold_class(KIB_CONST, "self.0 > KIB", "self.0 < KIB", BOTH_SIDES_OF_KIB)?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_constant_without_one_plain_value_is_not_read_as_the_boundary() -> Result<(), String> {
    for declaration in [
        "pub const KIB: u64 = 1 << 10;",
        "pub const KIB: u64 = 1024u64;",
    ] {
        assert_ne!(
            threshold_class(
                declaration,
                "self.0 > KIB",
                "self.0 >= KIB",
                BOTH_SIDES_OF_KIB
            )?,
            "exposed",
            "{declaration}"
        );
    }
    Ok(())
}

/// #19131: the threshold owner with no in-file tests, changed from `before` to
/// `after`, and `test` as `tests/t.rs`.
fn integration_class(before: &str, after: &str, test: &str) -> Result<String, String> {
    let kib = "    pub const fn kib(size: u64) -> Self { Self(size * 1024) }";
    let owner =
        |body: &str| format!("    pub const fn is_at_least_kib(&self) -> bool {{ {body} }}");
    let source = format!(
        "{KIB_CONST}\npub struct ByteSize(pub u64);\nimpl ByteSize {{\n    pub const fn b(b: u64) -> Self {{ Self(b) }}\n{kib}\n{}\n}}\n",
        owner(after)
    );
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,3 +5,3 @@\n {kib}\n-{}\n+{}\n }}\n",
        owner(before),
        owner(after)
    );
    let finding = predicate_finding_with(&source, &diff, Some(test))?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no classification: {finding}"))
}

const INTEGRATION_BODY: &str = "#[test]\nfn t() {\n    assert!(!ByteSize::b(1023).is_at_least_kib());\n    assert!(ByteSize::b(1024).is_at_least_kib());\n}\n";

#[test]
fn an_integration_test_that_imports_the_type_exposes_the_relational_predicate() -> Result<(), String>
{
    for import in [
        "use receiver_boundary::ByteSize;",
        "use receiver_boundary::{ByteSize, KIB};",
    ] {
        let test = format!("{import}\n{INTEGRATION_BODY}");
        assert_eq!(
            integration_class("self.0 > KIB", "self.0 >= KIB", &test)?,
            "exposed",
            "{import}"
        );
    }
    Ok(())
}

#[test]
fn an_integration_test_beside_the_boundary_or_on_an_alike_edit_is_not_exposed() -> Result<(), String>
{
    let far = "use receiver_boundary::ByteSize;\n#[test]\nfn t() {\n    assert!(!ByteSize::b(1023).is_at_least_kib());\n    assert!(ByteSize::b(2048).is_at_least_kib());\n}\n";
    assert_ne!(
        integration_class("self.0 > KIB", "self.0 >= KIB", far)?,
        "exposed"
    );
    let both = format!("use receiver_boundary::ByteSize;\n{INTEGRATION_BODY}");
    assert_ne!(
        integration_class("self.0 >= KIB", "self.0 == KIB", &both)?,
        "exposed"
    );
    Ok(())
}

#[test]
fn an_integration_test_on_its_own_or_a_renamed_type_is_not_exposed() -> Result<(), String> {
    // The test's own `ByteSize`: `cargo test` passes before and after.
    let local = format!(
        "pub struct ByteSize(pub u64);\nimpl ByteSize {{\n    pub const fn b(b: u64) -> Self {{ Self(b) }}\n    pub const fn is_at_least_kib(&self) -> bool {{ self.0 >= 1024 }}\n}}\n{INTEGRATION_BODY}"
    );
    assert_ne!(
        integration_class("self.0 > KIB", "self.0 >= KIB", &local)?,
        "exposed"
    );
    // A foreign crate's type of the same name.
    let foreign = format!("use other_crate::ByteSize;\n{INTEGRATION_BODY}");
    assert_ne!(
        integration_class("self.0 > KIB", "self.0 >= KIB", &foreign)?,
        "exposed"
    );
    // The name rebound to another item.
    let renamed = format!("use receiver_boundary::Other as ByteSize;\n{INTEGRATION_BODY}");
    assert_ne!(
        integration_class("self.0 > KIB", "self.0 >= KIB", &renamed)?,
        "exposed"
    );
    Ok(())
}

/// #20424, #20375: `source` holds the owner's comparison as `{cmp}`; the diff changes
/// it from `before` to `after`, and `body` is the integration test's body.
fn field_class(source: &str, before: &str, after: &str, body: &str) -> Result<String, String> {
    let changed = source.replace("{cmp}", after);
    let line = source
        .lines()
        .position(|line| line.contains("{cmp}"))
        .ok_or("no comparison in the source")?;
    let text = source.lines().nth(line).ok_or("no comparison line")?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{0} +{0} @@\n-{1}\n+{2}\n",
        line + 1,
        text.replace("{cmp}", before),
        text.replace("{cmp}", after),
    );
    let test = format!("use receiver_boundary::*;\n\n#[test]\nfn t() {{\n    {body}\n}}\n");
    let finding = predicate_finding_with(&changed, &diff, Some(&test))?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no classification: {finding}"))
}

/// A two-field type whose owner compares with a parameter; `extra` goes into
/// the `impl` block.
fn quota(extra: &str) -> String {
    format!(
        "#[derive(Default)]\npub struct Quota {{\n    pub used: u64,\n    pub limit: u64,\n}}\nimpl Quota {{\n{extra}\n    pub fn over(&self, n: u64) -> bool {{\n        {{cmp}}\n    }}\n}}\n"
    )
}

const PLAIN_NEW: &str =
    "    pub fn new(limit: u64) -> Self {\n        Self { limit, used: 0 }\n    }";

fn quota_class(extra: &str, body: &str) -> Result<String, String> {
    field_class(&quota(extra), "n > self.limit", "n >= self.limit", body)
}

#[test]
fn a_named_field_receiver_on_the_boundary_exposes_the_comparison() -> Result<(), String> {
    for (extra, body) in [
        ("", "assert!(!Quota { used: 1, limit: 2 }.over(2));"),
        (
            "",
            "let quota = Quota { used: 1, limit: 2 };\n    assert_eq!(quota.over(2), false);",
        ),
        (
            PLAIN_NEW,
            "let quota = Quota::new(1_000);\n    assert!(!quota.over(1000));",
        ),
        (PLAIN_NEW, "assert!(!Quota::new(2).over(2u64));"),
    ] {
        assert_eq!(quota_class(extra, body)?, "exposed", "{body}");
    }
    let with_text = "pub struct Quota {\n    pub name: &'static str,\n    limit: usize,\n}\nimpl Quota {\n    pub fn new(name: &'static str, limit: usize) -> Quota {\n        Quota { name, limit }\n    }\n    pub fn full(&self) -> bool {\n        {cmp}\n    }\n}\n";
    assert_eq!(
        field_class(
            with_text,
            "self.limit > 10",
            "self.limit >= 10",
            "let quota = Quota::new(\"a\", 10);\n    assert!(!quota.full());"
        )?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_tuple_field_receiver_reads_a_let_and_a_parameter() -> Result<(), String> {
    let source = "pub struct Size(pub u64);\nimpl Size {\n    pub fn over(&self, n: u64) -> bool {\n        {cmp}\n    }\n}\n";
    let class = |body: &str| field_class(source, "self.0 > n", "self.0 >= n", body);
    assert_eq!(class("assert!(!Size(10).over(10));")?, "exposed");
    assert_eq!(
        class("let size = Size(10);\n    assert!(!size.over(10));")?,
        "exposed"
    );
    // The field's index is not the boundary.
    assert_ne!(class("assert!(Size(10).over(0));")?, "exposed");
    Ok(())
}

#[test]
fn a_tuple_receiver_reads_only_what_the_call_uses() -> Result<(), String> {
    let size = |parameters: &str| {
        format!(
            "pub struct Size(pub u64);\nimpl Size {{\n    pub fn full(&self, {parameters}) -> bool {{\n        {{cmp}}\n    }}\n}}\n"
        )
    };
    for (parameters, operand, body, exposed) in [
        // The unused argument may be anything when the boundary is fixed.
        (
            "_strict: bool",
            "10",
            "assert!(Size(10).full(false));",
            true,
        ),
        ("n: u64", "n", "assert!(Size(2).full(2));", true),
        // The compiled call compares 9.
        (
            "#[cfg(any())] spare: u64, n: u64, _other: u64",
            "n",
            "assert!(!Size(2).full(9, 2));",
            false,
        ),
        // The borrow changes the field before the call.
        (
            "n: u64",
            "n",
            "let size: &mut Size = &mut Size(2);\n    size.0 = 9;\n    assert!(size.full(2));",
            false,
        ),
    ] {
        let class = field_class(
            &size(parameters),
            &format!("self.0 > {operand}"),
            &format!("self.0 >= {operand}"),
            body,
        )?;
        assert_eq!(class == "exposed", exposed, "{parameters} {body}: {class}");
    }
    Ok(())
}

/// A tuple struct whose first field the owner compares with a parameter.
fn size(fields: &str, constructor: &str, rest: &str) -> String {
    format!(
        "pub struct Size({fields});\nimpl Size {{\n    {constructor}\n    pub fn over(&self, n: u64) -> bool {{\n        {{cmp}}\n    }}\n}}\n{rest}"
    )
}

fn size_class(source: &str, body: &str) -> Result<String, String> {
    field_class(source, "n > self.0", "n >= self.0", body)
}

#[test]
fn a_plain_constructor_of_a_tuple_struct_is_read() -> Result<(), String> {
    let new = "pub fn new(limit: u64) -> Self {\n        Self(limit)\n    }";
    let rival = "pub struct Lid(pub u64);\nimpl Lid {\n    pub fn new(limit: u64) -> Self {\n        Self(limit + 1)\n    }\n}\n";
    let body = "assert!(!Size::new(5).over(5));";
    for (source, body) in [
        (size("u64", new, ""), body),
        (
            size("u64", new, ""),
            "let size = Size::new(5);\n    assert!(!size.over(5));",
        ),
        // Another type has a constructor of the name.
        (size("u64", new, rival), body),
        (
            size(
                "u64, &'static str",
                "pub fn new(limit: u64, name: &'static str) -> Size {\n        Size(limit, name)\n    }",
                "",
            ),
            "assert!(!Size::new(5, \"a\").over(5));",
        ),
        (
            size("pub u64, pub bool", "", ""),
            "assert!(!Size(5, true).over(5));",
        ),
    ] {
        assert_eq!(size_class(&source, body)?, "exposed", "{source} {body}");
    }
    Ok(())
}

#[test]
fn a_tuple_constructor_that_stores_something_else_is_not_read() -> Result<(), String> {
    let plain = "pub fn new(limit: u64) -> Self {\n        Self(limit)\n    }";
    for (source, body) in [
        (
            size(
                "u64",
                "pub fn new(limit: u64) -> Self {\n        Self(limit.max(9))\n    }",
                "",
            ),
            "assert!(!Size::new(5).over(5));",
        ),
        // The compared field is the first one.
        (
            size(
                "u64, u64",
                "pub fn new(used: u64, limit: u64) -> Self {\n        Self(limit, used)\n    }",
                "",
            ),
            "assert!(!Size::new(5, 9).over(5));",
        ),
        (size("u64, u64", "", ""), "assert!(!Size(9, 5).over(5));"),
        // Another function builds the value.
        (
            size(
                "u64",
                "pub fn new(limit: u64) -> Self {\n        build(limit)\n    }",
                "fn build(limit: u64) -> Size {\n    Size(limit + 1)\n}\n",
            ),
            "assert!(!Size::new(5).over(5));",
        ),
        (size("u64", plain, ""), "assert!(!Size::new(6).over(5));"),
    ] {
        assert_ne!(size_class(&source, body)?, "exposed", "{source} {body}");
    }
    Ok(())
}

#[test]
fn a_tuple_index_is_not_the_boundary_value() -> Result<(), String> {
    // #20424: `n = 1` equals the index of `pair.1`, whose value is 9. The test
    // passes before and after the edit.
    let source = "pub fn over(pair: (u64, u64), n: u64) -> bool {\n    {cmp}\n}\n";
    assert_ne!(
        field_class(
            source,
            "n > pair.1",
            "n >= pair.1",
            "assert!(!over((3, 9), 1));"
        )?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_named_field_receiver_beside_the_boundary_is_not_exposed() -> Result<(), String> {
    // `cargo test` passes on both versions of each.
    for body in [
        "let quota = Quota { used: 1, limit: 2 };\n    assert!(quota.over(3));\n    assert!(!quota.over(1));",
        // The other field holds the argument's value.
        "let quota = Quota { used: 2, limit: 7 };\n    assert!(!quota.over(2));",
        "let mut quota = Quota { used: 1, limit: 2 };\n    quota.limit = 9;\n    assert!(!quota.over(2));",
        "let quota = Quota { used: 1, limit: 2 };\n    let quota = Quota { limit: 9, ..quota };\n    assert!(!quota.over(2));",
        "let quota = Quota { used: 1, limit: 9 };\n    {\n        let quota = Quota { used: 1, limit: 2 };\n        let _ = quota.over(5);\n    }\n    assert!(!quota.over(2));",
        "#[cfg(any())]\n    let quota = Quota { used: 1, limit: 2 };\n    #[cfg(all())]\n    let quota = Quota { used: 1, limit: 9 };\n    assert!(!quota.over(2));",
    ] {
        assert_ne!(quota_class("", body)?, "exposed", "{body}");
    }
    // Both versions answer alike on the boundary.
    assert_ne!(
        field_class(
            &quota(""),
            "n >= self.limit",
            "n == self.limit",
            "let quota = Quota { used: 1, limit: 2 };\n    assert!(quota.over(2));"
        )?,
        "exposed"
    );
    // The edit moves the comparison to another field, which holds the same value.
    assert_ne!(
        field_class(
            &quota(""),
            "n == self.used",
            "n == self.limit",
            "let quota = Quota { used: 2, limit: 2 };\n    assert!(quota.over(2));"
        )?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_receiver_whose_construction_is_not_plain_is_not_read() -> Result<(), String> {
    for (extra, body) in [
        // Stores something other than its argument.
        (
            "    pub fn new(limit: u64) -> Self {\n        Self { limit: limit.max(5), used: 0 }\n    }",
            "assert!(!Quota::new(2).over(2));",
        ),
        (
            "    pub fn new(used: u64) -> Self {\n        Self { limit: 9, used }\n    }",
            "assert!(!Quota::new(2).over(2));",
        ),
        // Panics before the call, on both versions.
        (
            "    pub fn new(limit: u64) -> Self {\n        assert!(limit > 5);\n        Self { limit, used: 0 }\n    }",
            "assert!(!Quota::new(2).over(2));",
        ),
        (
            "",
            "assert!(!Quota { used: None.unwrap(), limit: 2 }.over(2));",
        ),
        // Another constructor may be the one compiled.
        (
            "    #[cfg(any())]\n    pub fn new(limit: u64) -> Self {\n        Self { limit, used: 0 }\n    }",
            "assert!(!Quota::new(2).over(2));",
        ),
        (
            "",
            "assert!(!Quota { limit: 0, ..Quota::default() }.over(0));",
        ),
        // The compiled test reads another `n`.
        (
            "",
            "#[cfg(any())]\n    let n = 2;\n    assert!(!Quota { used: 1, limit: 2 }.over(n));",
        ),
        (
            "",
            "#[cfg(any())]\n    let n = 2;\n    assert!(!Quota { used: 1, limit: n }.over(2));",
        ),
    ] {
        assert_ne!(quota_class(extra, body)?, "exposed", "{extra} {body}");
    }
    Ok(())
}

#[test]
fn an_import_in_an_inner_block_hides_the_bound_value() -> Result<(), String> {
    let source = format!(
        "{}#[allow(non_upper_case_globals)]\npub mod limits {{\n    pub const quota: super::Quota = super::Quota {{ used: 1, limit: 9 }};\n    pub const n: u64 = 9;\n}}\n",
        quota("")
    );
    for (inner, exposed) in [
        (
            "use receiver_boundary::limits::quota;\n        assert!(!quota.over(2));",
            false,
        ),
        (
            "use receiver_boundary::limits::n;\n        assert!(quota.over(n));",
            false,
        ),
        (
            "use receiver_boundary::limits::*;\n        assert!(quota.over(n));",
            false,
        ),
        (
            // The import's block does not mention either name.
            "{\n            use receiver_boundary::limits::*;\n        }\n        assert!(!quota.over(n));",
            true,
        ),
        (
            "use std::fmt::Debug;\n        assert!(!quota.over(n));",
            true,
        ),
        (
            // Only `spare` comes in; `limits` stays the integer.
            "use receiver_boundary::limits::{n as spare};\n        assert!(!quota.over(limits));",
            true,
        ),
    ] {
        let body = format!(
            "let quota = Quota {{ used: 1, limit: 2 }};\n    let n = 2;\n    let limits = 2;\n    let _ = quota.over(0);\n    {{\n        {inner}\n    }}"
        );
        let class = field_class(&source, "n > self.limit", "n >= self.limit", &body)?;
        assert_eq!(class == "exposed", exposed, "{inner}: {class}");
    }
    Ok(())
}

#[test]
fn a_constructor_changed_in_the_same_diff_is_not_read() -> Result<(), String> {
    // The old constructor stores 1, so the test passes before and after.
    let source = "pub struct Quota {\n    pub used: u64,\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn new(limit: u64) -> Self {\n        Self { used: 0, limit }\n    }\n    pub fn over(&self, n: u64) -> bool {\n        n >= self.limit\n    }\n}\n";
    let operator = "@@ -10 +10 @@\n-        n > self.limit\n+        n >= self.limit\n";
    let constructor =
        "@@ -7 +7 @@\n-        Self { used: limit, limit: 1 }\n+        Self { used: 0, limit }\n";
    let header = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n";
    let test =
        "use receiver_boundary::*;\n\n#[test]\nfn t() {\n    assert!(Quota::new(2).over(2));\n}\n";
    for (hunks, exposed) in [
        (operator.to_string(), true),
        (format!("{constructor}{operator}"), false),
    ] {
        let finding = predicate_finding_with(source, &format!("{header}{hunks}"), Some(test))?;
        assert_eq!(finding["classification"] == "exposed", exposed, "{finding}");
    }
    Ok(())
}

/// The predicate finding's class for the changed source `new` under the diff
/// `hunks`, with `test` as the body of an integration test.
fn rewritten_class(new: &str, hunks: &[&str], test: &str) -> Result<String, String> {
    let header = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n";
    let test = format!("use receiver_boundary::*;\n\n#[test]\nfn t() {{\n    {test}\n}}\n");
    let finding = predicate_finding_with(new, &format!("{header}{}", hunks.concat()), Some(&test))?;
    Ok(finding["classification"].as_str().unwrap_or("").to_string())
}

#[test]
fn a_constant_moved_with_the_operator_is_not_read() -> Result<(), String> {
    // `10 > 9` and `10 >= 10`: the test passes before and after.
    for (declaration, field, built) in [
        (
            "pub struct Quota {\n    pub limit: u64,\n}\n",
            "limit",
            "Quota { limit: 10 }",
        ),
        ("pub struct Quota(\n    pub u64,\n);\n", "0", "Quota(10)"),
    ] {
        let source = format!(
            "pub const CAP: u64 = 10;\n{declaration}impl Quota {{\n    pub fn over(&self) -> bool {{\n        self.{field} >= CAP\n    }}\n}}\n"
        );
        let operator =
            format!("@@ -7 +7 @@\n-        self.{field} > CAP\n+        self.{field} >= CAP\n");
        let constant = "@@ -1 +1 @@\n-pub const CAP: u64 = 9;\n+pub const CAP: u64 = 10;\n";
        let test = format!("assert!({built}.over());");
        assert_eq!(rewritten_class(&source, &[&operator], &test)?, "exposed");
        assert_ne!(
            rewritten_class(&source, &[constant, &operator], &test)?,
            "exposed"
        );
    }
    Ok(())
}

#[test]
fn an_owner_the_diff_changes_elsewhere_is_not_read() -> Result<(), String> {
    let source = "pub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self, m: u64, n: u64) -> bool {\n        n >= self.limit\n    }\n}\n";
    let operator = "@@ -6 +6 @@\n-        n > self.limit\n+        n >= self.limit\n";
    let early = "@@ -6,4 +6 @@\n-        if n == 2 {\n-            return true;\n-        }\n-        n > self.limit\n+        n >= self.limit\n";
    let swapped = "@@ -5,2 +5,2 @@\n-    pub fn over(&self, n: u64, m: u64) -> bool {\n-        n > self.limit\n+    pub fn over(&self, m: u64, n: u64) -> bool {\n+        n >= self.limit\n";
    let test = "assert!(Quota { limit: 2 }.over(3, 2));";
    assert_eq!(rewritten_class(source, &[operator], test)?, "exposed");
    assert_ne!(rewritten_class(source, &[early], test)?, "exposed");
    assert_ne!(rewritten_class(source, &[swapped], test)?, "exposed");

    let one_line = "pub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self, m: u64, n: u64) -> bool { n >= self.limit }\n}\n";
    let hunk = |parameters: &str| {
        format!(
            "@@ -5 +5 @@\n-    pub fn over(&self, {parameters}) -> bool {{ n > self.limit }}\n+    pub fn over(&self, m: u64, n: u64) -> bool {{ n >= self.limit }}\n"
        )
    };
    assert_eq!(
        rewritten_class(one_line, &[&hunk("m: u64, n: u64")], test)?,
        "exposed"
    );
    assert_ne!(
        rewritten_class(one_line, &[&hunk("n: u64, m: u64")], test)?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_change_that_stores_nothing_new_keeps_the_receiver() -> Result<(), String> {
    let test = "assert!(Quota(10).over());";
    for (above, inside) in [
        ("/// A quota.\n", ""),
        ("#[derive(Debug)]\n", ""),
        ("", "    pub fn name() -> &'static str { \"q\" }\n"),
        ("", "    pub fn doubled(n: u64) -> Self { Quota(n * 2) }\n"),
    ] {
        let source = format!(
            "{above}pub struct Quota(pub u64);\nimpl Quota {{\n{inside}    pub fn over(&self) -> bool {{\n        self.0 >= 10\n    }}\n}}\n"
        );
        let added = if above.is_empty() {
            format!("@@ -2,0 +3 @@\n+{inside}")
        } else {
            format!("@@ -0,0 +1 @@\n+{above}")
        };
        let operator = "@@ -4 +5 @@\n-        self.0 > 10\n+        self.0 >= 10\n";
        assert_eq!(
            rewritten_class(&source, &[&added, operator], test)?,
            "exposed",
            "{source}"
        );
    }
    let source = "pub struct Quota(\n    // count\n    pub u64,\n);\nimpl Quota {\n    pub fn over(&self) -> bool {\n        // at or above\n\n        self.0 >= 10\n    }\n}\n";
    let field = "@@ -1,0 +2 @@\n+    // count\n";
    let owner =
        "@@ -6 +7,3 @@\n-        self.0 > 10\n+        // at or above\n+\n+        self.0 >= 10\n";
    assert_eq!(rewritten_class(source, &[field, owner], test)?, "exposed");
    Ok(())
}

#[test]
fn a_struct_that_may_not_be_the_plain_one_is_not_read() -> Result<(), String> {
    let plain = "pub struct Quota {\n    pub limit: u64,\n}\n";
    let owner = "impl Quota {\n    pub fn over(&self, n: u64) -> bool {\n        {cmp}\n    }\n}\n";
    let class = |declaration: &str, body: &str| {
        field_class(
            &format!("{declaration}{owner}"),
            "n > self.limit",
            "n >= self.limit",
            body,
        )
    };
    let body = "assert!(!Quota { limit: 2 }.over(2));";
    assert_eq!(class(plain, body)?, "exposed");
    for declaration in [
        // An attribute macro could rewrite the fields.
        format!("#[rewritten]\n{plain}"),
        // Either struct may be the compiled one.
        format!("#[cfg(any())]\n{plain}#[cfg(all())]\n{plain}"),
        // A macro may declare another one of the name.
        format!("macro_rules! named {{ ($name:ident) => {{ struct $name; }}; }}\n{plain}"),
        format!("{plain}pub mod other {{ pub struct Quota {{ pub limit: u64 }} }}\n"),
        "pub struct Quota {\n    #[rewritten]\n    pub limit: u64,\n}\n".to_string(),
    ] {
        assert_ne!(class(&declaration, body)?, "exposed", "{declaration}");
    }
    // A float has no integer boundary.
    assert_ne!(
        field_class(
            "pub struct Quota {\n    pub limit: f64,\n}\nimpl Quota {\n    pub fn over(&self) -> bool {\n        {cmp}\n    }\n}\n",
            "self.limit > 2.0",
            "self.limit >= 2.0",
            "assert!(!Quota { limit: 2.0 }.over());",
        )?,
        "exposed"
    );
    Ok(())
}

#[test]
fn an_item_added_or_removed_below_the_owner_keeps_the_receiver() -> Result<(), String> {
    // Hunks as `git diff` writes them: the owner's own closing brace is part of
    // the change.
    let test = "assert!(Quota::new(10).over());";
    let head = "pub struct Quota(pub u64);\nimpl Quota {\n    pub const fn new(limit: u64) -> Self {\n        Quota(limit)\n    }\n    pub fn over(&self) -> bool {\n        self.0 >= 10\n    }\n";
    let added = format!(
        "{head}}}\n\nimpl Default for Quota {{\n    fn default() -> Self {{\n        Quota::new(3)\n    }}\n}}\n"
    );
    let added_hunk = "@@ -7,3 +7,9 @@\n-        self.0 > 10\n+        self.0 >= 10\n+    }\n+}\n+\n+impl Default for Quota {\n+    fn default() -> Self {\n+        Quota::new(3)\n     }\n }\n";
    assert_eq!(rewritten_class(&added, &[added_hunk], test)?, "exposed");
    let removed = format!("{head}}}\n");
    let removed_hunk = "@@ -7,6 +7,3 @@\n-        self.0 > 10\n-    }\n-    pub fn zero(&self) -> bool {\n-        self.0 == 0\n+        self.0 >= 10\n     }\n }\n";
    assert_eq!(rewritten_class(&removed, &[removed_hunk], test)?, "exposed");
    Ok(())
}

#[test]
fn a_declaration_the_diff_removes_is_not_overlooked() -> Result<(), String> {
    // Each old version answers `true` too, so the test sees no difference.
    let test = "assert!(Quota { limit: 10 }.over());";
    let source = "pub const CAP: u64 = 10;\npub struct Quota {\n    pub limit: u64,\n}\npub mod inner {\n    use super::*;\n    impl Quota {\n        pub fn over(&self) -> bool {\n            self.limit >= CAP\n        }\n    }\n}\npub mod other {\n    pub const LOW: u64 = 9;\n}\n";
    let operator = "@@ -10 +9 @@\n-            self.limit > CAP\n+            self.limit >= CAP\n";
    let unrelated = "@@ -7 +6,0 @@\n-    const LOW: u64 = 9;\n";
    assert_eq!(
        rewritten_class(source, &[unrelated, operator], test)?,
        "exposed"
    );
    for removed in [
        "    const CAP: u64 = 9;",
        "    use super::other::LOW as CAP;",
    ] {
        let hunk = format!("@@ -7 +6,0 @@\n-{removed}\n");
        assert_ne!(
            rewritten_class(source, &[&hunk, operator], test)?,
            "exposed",
            "{removed}"
        );
    }

    // The old build had another constructor, which stored one less.
    let source = "pub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn new(limit: u64) -> Self {\n        Self { limit }\n    }\n}\nimpl Quota {\n    pub fn over(&self) -> bool {\n        self.limit >= 10\n    }\n}\n";
    let test = "assert!(Quota::new(10).over());";
    let hidden = "@@ -4 +3,0 @@\n-#[cfg(any())]\n";
    let operator = "@@ -12 +11 @@\n-        self.limit > 10\n+        self.limit >= 10\n";
    let lone_operator = "@@ -11 +11 @@\n-        self.limit > 10\n+        self.limit >= 10\n";
    assert_eq!(rewritten_class(source, &[lone_operator], test)?, "exposed");
    assert_ne!(
        rewritten_class(source, &[hidden, operator], test)?,
        "exposed"
    );
    Ok(())
}

#[test]
fn an_old_method_import_or_macro_that_gave_another_answer_is_not_overlooked() -> Result<(), String>
{
    // `added` replaces `removed` on line 1; the operator edit is on `line`.
    let class = |new: &str, removed: &str, test: &str| -> Result<String, String> {
        let added = new.lines().next().ok_or("no first line")?;
        let line = new
            .lines()
            .position(|line| line.contains(">="))
            .ok_or("no comparison")?
            + 1;
        let text = new.lines().nth(line - 1).ok_or("no comparison")?;
        let old = text.replace(">=", ">");
        let first = format!("@@ -1 +1 @@\n-{removed}\n+{added}\n");
        let operator = format!("@@ -{line} +{line} @@\n-{old}\n+{text}\n");
        rewritten_class(new, &[&first, &operator], test)
    };
    let quota = "pub struct Quota {\n    pub limit: u64,\n}\n";
    let test = "assert!(Quota { limit: 10 }.over());";
    let literal = format!(
        "{quota}impl Quota {{\n    pub fn over(&self) -> bool {{\n        self.limit >= 10\n    }}\n}}\n"
    );
    let constant = literal.replace(">= 10", ">= LIM");
    let raised = "pub mod hi {\n    pub const LIM: u64 = 10;\n}\npub mod lo {\n    pub const LIM: u64 = 9;\n}\n";
    for (new, removed, exposed) in [
        // The test called the trait's method, which takes the value itself.
        (
            format!(
                "pub trait Cmp: Sized {{ fn above(self) -> bool {{ true }} }}\nimpl Cmp for Quota {{}}\n{literal}"
            ),
            "pub trait Cmp: Sized { fn over(self) -> bool { true } }",
            false,
        ),
        (
            format!(
                "pub trait Cmp: Sized {{ fn above(self) -> bool {{ true }} }}\nimpl Cmp for Quota {{}}\n{literal}"
            ),
            "pub trait Cmp: Sized { fn below(self) -> bool { true } }",
            true,
        ),
        // The constant came from the other module.
        (
            format!("use hi as limits;\nuse limits::LIM;\n{raised}{constant}"),
            "use lo as limits;",
            false,
        ),
        // The test's `Quota` was another type.
        (
            format!("pub mod api {{ pub use super::Quota; }}\n{literal}"),
            "pub mod api { pub use super::Legacy as Quota; }",
            false,
        ),
        // An `impl` for every `Pool` leaves `Quota` alone; one for every type may not.
        (
            format!(
                "impl<T> Outside for Pool<T> {{ fn put(&self) {{}} }}\npub struct Pool<T>(pub T);\n{literal}"
            ),
            "",
            true,
        ),
        (format!("impl<T> Outside for T {{}}\n{literal}"), "", false),
        // A getter with the field's name is no part of the comparison.
        (
            format!("impl Quota {{ pub fn limit(&self) -> u64 {{ self.limit }} }}\n{literal}"),
            "impl Quota { }",
            true,
        ),
        // An `impl` the old file held in a constant's block.
        (
            format!("\n{literal}"),
            "const _: () = { implement!(Quota); };",
            false,
        ),
        (
            format!("\n{literal}"),
            "const REGISTER: () = { impl external::Cmp for Quota {} };",
            false,
        ),
        (
            format!("\n{literal}"),
            "const _: () = assert!(size_of::<Quota>() == 8);",
            false,
        ),
        (
            format!("\n{literal}"),
            "static NAMES: [u8; 1] = [first!()];",
            false,
        ),
        (
            format!("\nconst _: () = assert!(size_of::<Quota>() == 8);\n{literal}"),
            "const SPARE: [u8; 1] = [1];",
            true,
        ),
        (
            format!("\n{literal}pub trait Local {{ fn other(&self) {{}} }}\n"),
            "impl Local for Quota {}",
            true,
        ),
        (
            format!("\n{literal}"),
            "const _: () = { impl std::fmt::Display for Quota { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, \"q\") } } };",
            true,
        ),
        (
            format!("\nuse {{std::fmt, external::Write}};\n{literal}"),
            "impl Write for Quota {}",
            false,
        ),
        // Only the standard library's trait is known to have no such method.
        (
            format!("\n{literal}"),
            "impl external::Write for Quota {}",
            false,
        ),
        (
            format!("\nuse external::Write;\n{literal}"),
            "impl Write for Quota {}",
            false,
        ),
        (
            format!("\nuse std::fmt;\n{literal}"),
            "impl fmt::Write for Quota {}",
            true,
        ),
        // The glob may be where the name comes from.
        (
            format!("\nuse external::*;\n{literal}"),
            "impl Write for Quota {}",
            false,
        ),
        (
            format!("\nuse {{std::collections::*, external::*}};\n{literal}"),
            "impl Write for Quota {}",
            false,
        ),
        // The file's own `Cmp` is not the one the `impl` spells.
        (
            format!("\npub trait Cmp {{}}\npub mod spare {{ pub use external::Cmp; }}\n{literal}"),
            "impl crate::spare::Cmp for Quota {}",
            false,
        ),
        (
            format!("\nuse std::fmt::*;\n{literal}pub mod tests {{\n    use super::*;\n}}\n"),
            "impl Write for Quota {}",
            true,
        ),
        // `Iterator` has no method called like the owner.
        (
            format!("\n{literal}"),
            "impl Iterator for Quota { type Item = u8; fn next(&mut self) -> Option<u8> { None } }",
            true,
        ),
        // Edits that change no value.
        (
            format!("pub(crate) const fn unrelated() {{}}\n{literal}"),
            "use std::collections::*;",
            true,
        ),
        (
            format!("impl Other {{ pub fn limit() -> u64 {{ 1 }} }}\npub struct Other;\n{literal}"),
            "impl Other { pub fn limit() -> u64 { 2 } }",
            true,
        ),
    ] {
        let found = class(&new, removed, test)?;
        assert_eq!(found == "exposed", exposed, "{removed}: {found}\n{new}");
    }
    Ok(())
}

#[test]
fn two_methods_changed_in_one_diff_keep_their_receivers() -> Result<(), String> {
    let source = "pub struct Size(pub u64);\nimpl Size {\n    pub fn big(&self) -> bool {\n        self.0 >= 10\n    }\n    pub fn low(&self) -> bool {\n        self.0 <= 5\n    }\n}\n";
    let big = "@@ -4 +4 @@\n-        self.0 > 10\n+        self.0 >= 10\n";
    let low = "@@ -7 +7 @@\n-        self.0 < 5\n+        self.0 <= 5\n";
    let test = "assert_eq!(Size(10).big(), true);\n    assert_eq!(Size(5).low(), true);";
    let test = format!("use receiver_boundary::*;\n\n#[test]\nfn t() {{\n    {test}\n}}\n");
    let header = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n";
    let findings = predicate_findings_in(
        &[("src/lib.rs", source), ("tests/t.rs", &test)],
        &format!("{header}{big}{low}"),
    )?;
    let read: Vec<_> = findings
        .iter()
        .map(|finding| {
            (
                &finding["canonical_gap"]["owner"],
                &finding["classification"],
            )
        })
        .collect();
    let exposed = Value::from("exposed");
    let owners = ["impl Size::big", "impl Size::low"].map(Value::from);
    let expected: Vec<_> = owners.iter().map(|owner| (owner, &exposed)).collect();
    assert_eq!(read, expected);
    Ok(())
}

#[test]
fn a_constant_the_test_expects_is_compared_with_its_old_value() -> Result<(), String> {
    // `false` and then `true` on both sides of the assertion.
    let source = "pub mod want {\n    pub const OVER: bool = true;\n    pub const SPARE: u64 = 2;\n}\npub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self) -> bool {\n        self.limit >= 10\n    }\n}\n";
    let operator = "@@ -10 +10 @@\n-        self.limit > 10\n+        self.limit >= 10\n";
    let expected =
        "@@ -2 +2 @@\n-    pub const OVER: bool = false;\n+    pub const OVER: bool = true;\n";
    let spare = "@@ -3 +3 @@\n-    pub const SPARE: u64 = 1;\n+    pub const SPARE: u64 = 2;\n";
    let test = "assert_eq!(Quota { limit: 10 }.over(), want::OVER);";
    assert_ne!(
        rewritten_class(source, &[expected, operator], test)?,
        "exposed"
    );
    assert_eq!(
        rewritten_class(source, &[spare, operator], test)?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_name_the_test_expects_that_now_means_another_constant_is_not_read() -> Result<(), String> {
    // `false` and then `true` on both sides of each assertion.
    let quota = "pub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self) -> bool {\n        self.limit >= 10\n    }\n}\n";
    let twins = "pub mod a {\n    pub const OVER: bool = false;\n}\npub mod b {\n    pub const OVER: bool = true;\n}\n";
    let base = "pub mod base {\n    pub const OVER: bool = false;\n}\n";
    let class = |above: &str, line: usize, removed: Option<&str>, expected: &str| {
        let new = format!("{above}{quota}");
        let added = above.lines().nth(line - 1).ok_or("no such line")?;
        let at = above.lines().count() + 6;
        let (first, old_at) = match removed {
            Some(removed) => (format!("@@ -{line} +{line} @@\n-{removed}\n+{added}\n"), at),
            None => (format!("@@ -{},0 +{line} @@\n+{added}\n", line - 1), at - 1),
        };
        let operator =
            format!("@@ -{old_at} +{at} @@\n-        self.limit > 10\n+        self.limit >= 10\n");
        let test = format!("assert_eq!(Quota {{ limit: 10 }}.over(), {expected});");
        rewritten_class(&new, &[&first, &operator], &test)
    };
    for (above, line, removed, expected, exposed) in [
        // An equal constant stays in another module.
        (
            "pub mod want {\n    pub const OVER: bool = true;\n}\npub mod spare {\n    pub const OVER: bool = false;\n}\n".to_string(),
            2,
            Some("    pub const OVER: bool = false;"),
            "want::OVER",
            false,
        ),
        // A new constant hides the one a glob gave.
        (
            format!("{base}pub mod want {{\n    pub use super::base::*;\n    pub const OVER: bool = true;\n}}\n"),
            6,
            None,
            "want::OVER",
            false,
        ),
        // A new constant replaces a trait's default.
        (
            "pub struct K;\npub trait Want {\n    const OVER: bool = false;\n}\nimpl Want for K {\n    const OVER: bool = true;\n}\n".to_string(),
            6,
            None,
            "<K as Want>::OVER",
            false,
        ),
        // The name is re-exported from elsewhere.
        (format!("{twins}pub use b::OVER;\n"), 7, Some("pub use a::OVER;"), "OVER", false),
        (format!("{twins}pub use b as want;\n"), 7, Some("pub use a as want;"), "want::OVER", false),
        (
            format!("{twins}pub use b::{{OVER as WANT}};\n"),
            7,
            Some("pub use a::{OVER as WANT};"),
            "WANT",
            false,
        ),
        (
            "pub mod a { pub mod want { pub const OVER: bool = false; } }\npub mod b { pub mod want { pub const OVER: bool = true; } }\npub use b::want::{self};\n".to_string(),
            3,
            Some("pub use a::want::{self};"),
            "want::OVER",
            false,
        ),
        // The compiler left the import out, so the glob gave the name.
        (
            format!("{twins}pub use a::*;\n#[cfg(all())]\npub use b::OVER;\n"),
            8,
            Some("#[cfg(any())]"),
            "OVER",
            false,
        ),
        // The test does not spell what changed.
        (format!("{twins}pub use b::OVER as SPARE;\n"), 7, Some("pub use a::OVER as SPARE;"), "b::OVER", true),
        (format!("{twins}pub const SPARE: bool = true;\n"), 7, None, "b::OVER", true),
    ] {
        let found = class(&above, line, removed, expected)?;
        assert_eq!(found == "exposed", exposed, "{expected}: {found}\n{above}");
    }
    Ok(())
}

#[test]
fn a_constructor_in_another_file_the_diff_changes_is_not_read() -> Result<(), String> {
    // The old constructor halves its argument, so the test passes before and after.
    let files = [
        (
            "src/lib.rs",
            "mod build;\nmod spare;\npub struct Size(pub u64);\nimpl Size {\n    pub fn full(&self, n: u64) -> bool {\n        n >= self.0\n    }\n}\n",
        ),
        (
            "src/build.rs",
            "use super::*;\nimpl Size {\n    pub const fn of(v: u64) -> Self {\n        Size(v)\n    }\n}\n",
        ),
        ("src/spare.rs", "pub fn spare() -> u64 {\n    2\n}\n"),
        (
            "tests/t.rs",
            "use receiver_boundary::*;\n\n#[test]\nfn t() {\n    assert!(Size::of(10).full(10));\n}\n",
        ),
    ];
    let operator = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -6 +6 @@\n-        n > self.0\n+        n >= self.0\n";
    let spare = "diff --git a/src/spare.rs b/src/spare.rs\n--- a/src/spare.rs\n+++ b/src/spare.rs\n@@ -2 +2 @@\n-    1\n+    2\n";
    let build = "diff --git a/src/build.rs b/src/build.rs\n--- a/src/build.rs\n+++ b/src/build.rs\n@@ -4 +4 @@\n-        Size(v / 2)\n+        Size(v)\n";
    // `build` was another, now deleted file's stand-in.
    let replaced = "diff --git a/src/halve.rs b/src/halve.rs\ndeleted file mode 100644\n--- a/src/halve.rs\n+++ /dev/null\n@@ -1,6 +0,0 @@\n-use super::*;\n-impl Size {\n-    pub const fn of(v: u64) -> Self {\n-        Size(v / 2)\n-    }\n-}\n";
    let swapped = operator.replace(
        "@@ -6 +6 @@",
        "@@ -1 +1 @@\n-mod halve;\n+mod build;\n@@ -6 +6 @@",
    );
    // The other file stays, without the constructor.
    let emptied = "diff --git a/src/spare.rs b/src/spare.rs\n--- a/src/spare.rs\n+++ b/src/spare.rs\n@@ -1,6 +1,3 @@\n-use super::*;\n-impl Size {\n-    pub const fn of(v: u64) -> Self {\n-        Size(v / 2)\n-    }\n-}\n+pub fn spare() -> u64 {\n+    2\n+}\n";
    let wired = operator.replace("@@ -6 +6 @@", "@@ -0,0 +1 @@\n+mod build;\n@@ -5 +6 @@");
    for diff in [format!("{replaced}{swapped}"), format!("{emptied}{wired}")] {
        let finding = predicate_finding_in(&files, &diff)?;
        assert_ne!(finding["classification"], "exposed", "{finding}");
    }
    for (hunk, exposed) in [("", true), (spare, true), (build, false)] {
        let finding = predicate_finding_in(&files, &format!("{hunk}{operator}"))?;
        assert_eq!(finding["classification"] == "exposed", exposed, "{finding}");
    }
    Ok(())
}

#[test]
fn a_trait_the_old_code_gave_the_type_elsewhere_is_not_overlooked() -> Result<(), String> {
    // In the old code `Cmp::over(self)` answered the test.
    let quota = "pub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self) -> bool {\n        self.limit >= 10\n    }\n}\npub mod ext;\npub mod names;\n";
    let test = "use external::Cmp;\nuse receiver_boundary::*;\n\n#[test]\nfn t() {\n    assert!(Quota { limit: 10 }.over());\n}\n";
    let header = |file: &str| format!("diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n");
    let alias = "pub type Held = crate::Quota;\npub use crate::Quota as Kept;\n";
    // The last line of `ext.rs` replaces the removed line; with no `ext.rs` the
    // line goes from the top of the owner's file.
    let rate = "impl external::Cmp\nfor crate::Rate {}\n";
    for (ext, removed, exposed) in [
        ("\n", "impl external::Cmp for crate::Quota {}", false),
        ("\n", "impl external::Cmp for crate::Rate {}", true),
        ("\n", "impl std::fmt::Write for crate::Quota {}", true),
        ("\n", "pub trait Cmp { fn over(self) -> bool; }", false),
        (rate, "for crate::Quota {}", false),
        (rate, "for crate::Other {}", true),
        (
            "use crate::Quota as Q;\n\n",
            "impl external::Cmp for Q {}",
            false,
        ),
        (
            "use crate::names::Held;\n\n",
            "impl external::Cmp for Held {}",
            false,
        ),
        (
            "use crate::names::Kept;\n\n",
            "impl external::Cmp for Kept {}",
            false,
        ),
        ("", "fn hidden() { impl external::Cmp for Quota {} }", false),
        ("", "fn hidden() { let _ = 1; }", true),
        ("", "#[derive(external::MakeCmp)]", false),
        ("", "#[derive(Clone, Debug)]", true),
    ] {
        let at = ext.lines().count().max(1);
        let added = ext.lines().last().unwrap_or_default();
        let hunk = format!("@@ -{at} +{at} @@\n-{removed}\n+{added}\n");
        let source = format!("\n{quota}");
        let diff = if ext.is_empty() {
            format!("{}{hunk}", header("src/lib.rs"))
        } else {
            format!("{}{hunk}{}", header("src/ext.rs"), header("src/lib.rs"))
        };
        let diff =
            format!("{diff}@@ -7 +7 @@\n-        self.limit > 10\n+        self.limit >= 10\n");
        let files = [
            ("src/lib.rs", source.as_str()),
            ("src/ext.rs", ext),
            ("src/names.rs", alias),
            ("tests/t.rs", test),
        ];
        let finding = predicate_finding_in(&files, &diff)?;
        assert_eq!(
            finding["classification"] == "exposed",
            exposed,
            "{removed}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn an_argument_that_leaves_the_test_never_reaches_the_call() -> Result<(), String> {
    let source = "pub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self, _strict: bool) -> bool {\n        self.limit >= 10\n    }\n}\n";
    let hunk = "@@ -6 +6 @@\n-        self.limit > 10\n+        self.limit >= 10\n";
    for (argument, exposed) in [("true", true), ("return", false)] {
        let test = format!("assert!(Quota {{ limit: 10 }}.over({argument}));");
        let class = rewritten_class(source, &[hunk], &test)?;
        assert_eq!(class == "exposed", exposed, "{argument}: {class}");
    }
    Ok(())
}

#[test]
fn another_crates_trait_in_scope_may_answer_the_call() -> Result<(), String> {
    // `external::Cmp::over(self)` goes before the owner's `&self`, in both
    // versions, so the test holds whatever the owner does.
    let owner = "pub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self) -> bool {\n        self.limit >= 10\n    }\n}\nimpl external::Cmp for Quota {}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -6 +6 @@\n-        self.limit > 10\n+        self.limit >= 10\n";
    for (tail, imports, exposed) in [
        ("", "", true),
        (
            "use std::{error::Error as Shield, fmt};\nimpl Shield for Quota {}\n",
            "use std::error::Error;",
            true,
        ),
        ("", "use external::Other;", true),
        ("", "use external::Cmp;", false),
        ("", "use external::Cmp as _;", false),
        ("", "use external::prelude::*;", false),
        ("pub use external::Cmp;\n", "", false),
        ("pub use external::prelude::*;\n", "", false),
        (
            "use external::Cmp as Shield;\nimpl Shield for Quota {}\n",
            "",
            true,
        ),
    ] {
        let source = format!("{owner}{tail}");
        let test = format!(
            "use receiver_boundary::*;\n{imports}\n#[test]\nfn t() {{\n    assert!(Quota {{ limit: 10 }}.over());\n}}\n"
        );
        let files = [("src/lib.rs", source.as_str()), ("tests/t.rs", &test)];
        let finding = predicate_finding_in(&files, diff)?;
        assert_eq!(
            finding["classification"] == "exposed",
            exposed,
            "{tail} {imports}: {finding}"
        );
    }
    // A child test module reaches the private import, and the `impl` may be in
    // another file or in a function's body.
    let bare = owner.replace("impl external::Cmp for Quota {}\n", "");
    let within =
        "use super::*;\n\n#[test]\nfn t() {\n    assert!(Quota { limit: 10 }.over());\n}\n";
    let outside = "use receiver_boundary::*;\nuse external::Cmp;\n\n#[test]\nfn t() {\n    assert!(Quota { limit: 10 }.over());\n}\n";
    let sorted = |text: &str| text.replace("over", "is_sorted");
    let iterates = "impl Iterator for Quota {\n    type Item = u8;\n    fn next(&mut self) -> Option<u8> { None }\n}\n";
    let plain = outside.replace("use external::Cmp;", "");
    // No glob import, which would reach the trait by itself.
    let shown = outside
        .replace("receiver_boundary::*", "receiver_boundary::Quota")
        .replace("external::Cmp", "receiver_boundary::ext::Shown");
    let glob = outside.replace("external::Cmp", "external::prelude::*");
    let derefs = "impl std::ops::Deref for Quota {\n    type Target = u64;\n    fn deref(&self) -> &u64 { &self.limit }\n}\n";
    for (source, other, test, exposed) in [
        (
            format!("{owner}use external::Cmp;\n#[cfg(test)]\nmod tests;\n"),
            ("src/tests.rs", within),
            None,
            false,
        ),
        (
            format!("{owner}#[cfg(test)]\nmod tests;\n"),
            ("src/tests.rs", within),
            None,
            true,
        ),
        (
            format!("{bare}mod ext;\n"),
            ("src/ext.rs", "impl external::Cmp for crate::Quota {}\n"),
            Some(outside),
            false,
        ),
        (
            format!("{bare}mod ext;\n"),
            ("src/ext.rs", "impl external::Cmp for crate::Rate {}\n"),
            Some(outside),
            true,
        ),
        (
            format!("{bare}fn hidden() {{\n    impl external::Cmp for Quota {{}}\n}}\n"),
            ("src/ext.rs", ""),
            Some(outside),
            false,
        ),
        (
            format!("{bare}{iterates}"),
            ("src/ext.rs", ""),
            Some(plain.as_str()),
            true,
        ),
        (
            sorted(&format!("{bare}{iterates}")),
            ("src/ext.rs", ""),
            Some(&sorted(&plain)),
            false,
        ),
        (
            format!("{bare}{derefs}"),
            ("src/ext.rs", ""),
            Some(glob.as_str()),
            true,
        ),
        // `ext` hands on the trait under another name.
        (
            format!("{owner}pub mod ext;\n"),
            ("src/ext.rs", "pub use external::Cmp as Shown;\n"),
            Some(shown.as_str()),
            false,
        ),
        (
            format!("{owner}pub mod ext;\n"),
            ("src/ext.rs", "pub use external::Cmp\n    as Shown;\n"),
            Some(shown.as_str()),
            false,
        ),
        (
            format!("{owner}pub mod ext;\n"),
            (
                "src/ext.rs",
                "pub use external::Cmp /* the gauge */ as Shown;\n",
            ),
            Some(shown.as_str()),
            false,
        ),
        (
            format!("{owner}pub mod ext;\n"),
            ("src/ext.rs", "pub use external::Other as Shown;\n"),
            Some(shown.as_str()),
            true,
        ),
        // `ext` hands on the whole crate, trait and all.
        (
            format!("{owner}mod ext;\npub use ext::*;\n"),
            ("src/ext.rs", "pub use external::*;\n"),
            Some(plain.as_str()),
            false,
        ),
        (
            format!("{owner}mod ext;\npub use ext::*;\n"),
            ("src/ext.rs", "pub use std::fmt::*;\n"),
            Some(plain.as_str()),
            true,
        ),
    ] {
        let mut files = vec![("src/lib.rs", source.as_str()), other];
        files.extend(test.map(|test| ("tests/t.rs", test)));
        let finding = predicate_finding_in(&files, diff)?;
        assert_eq!(
            finding["classification"] == "exposed",
            exposed,
            "{source}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn a_removed_macro_call_may_have_written_an_impl() -> Result<(), String> {
    // `gauge` is an `assert!` of the file's own, which gave `Quota` the trait.
    let gauge = "macro_rules! assert { ($ty:ty) => { impl external::Cmp for $ty {} }; }";
    let quota = "pub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self) -> bool {\n        self.limit >= 10\n    }\n}\n";
    let test = "use external::Cmp;\nuse receiver_boundary::Quota;\n\n#[test]\nfn t() {\n    assert!(Quota { limit: 10 }.over());\n}\n";
    for (first, removed, exposed) in [
        (gauge, "const _: () = { assert!(Quota); };", false),
        ("", "const SPARE: u64 = 1;", true),
    ] {
        let source = format!("{first}\n\n{quota}");
        let diff = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-{removed}\n+\n@@ -8 +8 @@\n-        self.limit > 10\n+        self.limit >= 10\n"
        );
        let files = [("src/lib.rs", source.as_str()), ("tests/t.rs", test)];
        let finding = predicate_finding_in(&files, &diff)?;
        assert_eq!(
            finding["classification"] == "exposed",
            exposed,
            "{removed}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn a_file_that_is_not_the_one_in_the_diff_leaves_the_old_answer_unknown() -> Result<(), String> {
    let source = "mod spare;\npub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self) -> bool {\n        self.limit >= 10\n    }\n}\n";
    let test = "use receiver_boundary::*;\n\n#[test]\nfn t() {\n    assert!(Quota { limit: 10 }.over());\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7 +7 @@\n-        self.limit > 10\n+        self.limit >= 10\ndiff --git a/src/spare.rs b/src/spare.rs\n--- a/src/spare.rs\n+++ b/src/spare.rs\n@@ -1 +1 @@\n-const SPARE: u64 = 1;\n+const SPARE: u64 = 2;\n";
    for (spare, exposed) in [
        ("const SPARE: u64 = 2;\n", true),
        ("const SPARE: u64 = 3;\n", false),
    ] {
        let files = [
            ("src/lib.rs", source),
            ("src/spare.rs", spare),
            ("tests/t.rs", test),
        ];
        let finding = predicate_finding_in(&files, diff)?;
        assert_eq!(
            finding["classification"] == "exposed",
            exposed,
            "{spare}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn a_removed_impl_counts_unless_its_trait_is_known() -> Result<(), String> {
    // The old test called `external::Cmp::over`, which takes the value itself.
    let source = "mod spare;\n\npub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self) -> bool {\n        self.limit >= 10\n    }\n}\n";
    let test = "use receiver_boundary::*;\n\n#[test]\nfn t() {\n    assert!(Quota { limit: 10 }.over());\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-impl external::Cmp for Quota {}\n+\n@@ -8 +8 @@\n-        self.limit > 10\n+        self.limit >= 10\n";
    for (spare, removed, exposed) in [
        ("pub trait CmpHelper {}\n", "external::Cmp", false),
        // The same name does not make it the same trait.
        ("pub trait Cmp {}\n", "external::Cmp", false),
        ("pub trait Cmp {}\n", "Cmp", false),
        ("pub trait Cmp {}\n", "spare::Cmp", true),
        ("pub trait Cmp {}\n", "crate::spare::Cmp", true),
        (
            "pub trait Cmp { fn over(self) -> bool; }\n",
            "spare::Cmp",
            false,
        ),
        // `spare` hands on the other crate's trait.
        (
            "pub use external::Cmp;\npub mod inner { pub trait Cmp {} }\n",
            "spare::Cmp",
            false,
        ),
    ] {
        let files = [
            ("src/lib.rs", source),
            ("src/spare.rs", spare),
            ("tests/t.rs", test),
        ];
        let diff = diff.replace("external::Cmp", removed);
        let finding = predicate_finding_in(&files, &diff)?;
        assert_eq!(
            finding["classification"] == "exposed",
            exposed,
            "{removed}: {finding}"
        );
    }
    Ok(())
}

/// Like [`field_class`], with extra source appended only on the new side of the diff.
fn field_class_with_new_only_suffix(
    template: &str,
    before: &str,
    after: &str,
    suffix_in_new: &str,
    suffix_hunk: &str,
    body: &str,
) -> Result<String, String> {
    let with_suffix = format!("{template}{suffix_in_new}");
    let changed = with_suffix.replace("{cmp}", after);
    let line = with_suffix
        .lines()
        .position(|line| line.contains("{cmp}"))
        .ok_or("no comparison in the source")?;
    let text = with_suffix.lines().nth(line).ok_or("no comparison line")?;
    let operator = format!(
        "@@ -{0} +{0} @@\n-{1}\n+{2}\n",
        line + 1,
        text.replace("{cmp}", before),
        text.replace("{cmp}", after),
    );
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{operator}{suffix_hunk}"
    );
    let test = format!("use receiver_boundary::*;\n\n#[test]\nfn t() {{\n    {body}\n}}\n");
    let finding = predicate_finding_with(&changed, &diff, Some(&test))?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no classification: {finding}"))
}

#[test]
fn added_reexport_in_the_same_diff_does_not_block_field_boundary() -> Result<(), String> {
    const TEMPLATE: &str = "pub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self, n: u64) -> bool {\n        {cmp}\n    }\n}\n";
    const BODY: &str = "assert!(Quota { limit: 10 }.over(10));";
    const PRELUDE_SUFFIX: &str = "pub mod prelude {\n    pub use super::Quota;\n}\n";
    const PRELUDE_HUNK: &str =
        "@@ -7,2 +7,6 @@\n     }\n }\n+pub mod prelude {\n+    pub use super::Quota;\n+}\n";
    assert_eq!(
        field_class_with_new_only_suffix(
            TEMPLATE,
            "n > self.limit",
            "n >= self.limit",
            PRELUDE_SUFFIX,
            PRELUDE_HUNK,
            BODY,
        )?,
        "exposed"
    );
    let glob_suffix = "pub mod other {\n    pub const SPARE: u64 = 1;\n}\npub mod prelude {\n    pub use super::Quota;\n    pub use super::other::*;\n}\n";
    let glob_hunk = "@@ -7,2 +7,12 @@\n     }\n }\n+pub mod other {\n+    pub const SPARE: u64 = 1;\n+}\n+pub mod prelude {\n+    pub use super::Quota;\n+    pub use super::other::*;\n+}\n";
    assert_ne!(
        field_class_with_new_only_suffix(
            TEMPLATE,
            "n > self.limit",
            "n >= self.limit",
            glob_suffix,
            glob_hunk,
            BODY,
        )?,
        "exposed"
    );
    let rename_template = "pub struct Quota {\n    pub limit: u64,\n}\npub struct Legacy {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self, n: u64) -> bool {\n        {cmp}\n    }\n}\n";
    let rename_suffix = "pub mod api {\n    pub use super::Legacy as Quota;\n}\n";
    let rename_hunk =
        "@@ -11,2 +11,5 @@\n     }\n }\n+pub mod api {\n+    pub use super::Legacy as Quota;\n+}\n";
    assert_ne!(
        field_class_with_new_only_suffix(
            rename_template,
            "n > self.limit",
            "n >= self.limit",
            rename_suffix,
            rename_hunk,
            BODY,
        )?,
        "exposed"
    );
    let shadow_suffix =
        "pub mod other {\n    pub struct Quota {\n        pub limit: u64,\n    }\n}\n";
    let shadow_hunk = "@@ -7,2 +7,7 @@\n     }\n }\n+pub mod other {\n+    pub struct Quota { pub limit: u64 }\n+}\n";
    let shadow_body =
        "use receiver_boundary::other::Quota;\n\nassert!(Quota { limit: 10 }.over(10));";
    assert_ne!(
        field_class_with_new_only_suffix(
            TEMPLATE,
            "n > self.limit",
            "n >= self.limit",
            shadow_suffix,
            shadow_hunk,
            shadow_body,
        )?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_private_import_an_inline_test_sees_is_compared() -> Result<(), String> {
    // `E` was `a::E`, which is `false`, so the test passes before and after.
    let source = "pub mod a {\n    pub const E: bool = false;\n}\npub mod b {\n    pub const E: bool = true;\n}\nuse b::E;\npub struct Quota {\n    pub limit: u64,\n}\nimpl Quota {\n    pub fn over(&self) -> bool {\n        self.limit >= 10\n    }\n}\npub mod other {\n    use super::a::E;\n    pub const SPARE: bool = E;\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn t() {\n        assert_eq!(Quota { limit: 10 }.over(), E);\n    }\n}\n";
    let header = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n";
    let operator = "@@ -13 +13 @@\n-        self.limit > 10\n+        self.limit >= 10\n";
    let switched = "@@ -7 +7 @@\n-use a::E;\n+use b::E;\n";
    let apart = "@@ -17 +17 @@\n-    use super::b::E;\n+    use super::a::E;\n";
    for (hunks, exposed) in [
        (operator.to_string(), true),
        (format!("{switched}{operator}"), false),
        (format!("{operator}{apart}"), true),
    ] {
        let finding = predicate_finding(source, &format!("{header}{hunks}"))?;
        assert_eq!(finding["classification"] == "exposed", exposed, "{finding}");
    }
    Ok(())
}
