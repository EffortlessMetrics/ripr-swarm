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
    let scratch = Scratch::create()?;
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
