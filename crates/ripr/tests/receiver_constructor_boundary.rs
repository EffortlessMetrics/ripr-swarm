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
    let scratch = Scratch::create()?;
    if let Some(test) = integration_test {
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
        std::fs::write(scratch.0.join("tests/t.rs"), test).map_err(|error| error.to_string())?;
    }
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
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "predicate")
        .cloned()
        .ok_or_else(|| format!("no predicate finding: {json}"))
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

/// #20424: `source` holds the owner's comparison as `{cmp}`; the diff changes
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
