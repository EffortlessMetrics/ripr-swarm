//! #20644: a returned comparison that is the owner's whole body
//! (`self.0 >= 10`) read `exposed` when the same diff deleted an early
//! return (`if self.0 == 10 { return true; }`) or a `let` the old tail read.
//! The tail's value is read from the new owner alone, and the old owner
//! returned the same value at the test's input, so the test passes on both
//! versions. With lines removed inside the owner, the old return is not
//! established and the direct return does not complete. A diff that changes
//! only the tail line keeps its reading.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const AFTER: &str = "pub struct N(pub u64);
impl N {
    pub fn big(&self) -> bool {
        self.0 >= 10
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_is_big() {
        assert!(N(10).big());
    }
}
";

/// The early return and the operator change, together.
const REMOVED_EARLY_RETURN: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,6 +3,3 @@ impl N {
     pub fn big(&self) -> bool {
-        if self.0 == 10 {
-            return true;
-        }
-        self.0 > 10
+        self.0 >= 10
     }
";

/// A removed `let` the old tail read.
const REMOVED_LET: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,4 +3,3 @@ impl N {
     pub fn big(&self) -> bool {
-        let q = self.0 + 1;
-        q > 10
+        self.0 >= 10
     }
";

/// Only the tail line changes: the test separates the versions.
const TAIL_ONLY: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -4 +4 @@ impl N {
-        self.0 > 10
+        self.0 >= 10
";

/// Removed lines that cannot decide the return: a comment, a blank line, the
/// old tail wrapped over two lines, a print and a `let` the old tail does not
/// read. The test fails on the old version.
const REMOVED_INERT_LINES: [(&str, &str); 6] = [
    (
        // Below the owner, a line that parses only where it stood.
        "removed blank line, and one more removed line below",
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -4,2 +4 @@ impl N {
-
-        self.0 > 10
+        self.0 >= 10
@@ -16 +14,0 @@ mod tests {
-        let _spare = 1;
",
    ),
    (
        "removed blank line",
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,4 +3,3 @@ impl N {
     pub fn big(&self) -> bool {
-
-        self.0 > 10
+        self.0 >= 10
     }
",
    ),
    (
        "unwrapped tail",
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,4 +3,3 @@ impl N {
     pub fn big(&self) -> bool {
-        self.0
-            > 10
+        self.0 >= 10
     }
",
    ),
    (
        "removed comment",
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,4 +3,3 @@ impl N {
     pub fn big(&self) -> bool {
-        // More than ten.
-        self.0 > 10
+        self.0 >= 10
     }
",
    ),
    (
        "removed print",
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,4 +3,3 @@ impl N {
     pub fn big(&self) -> bool {
-        println!(\"checking {}\", self.0);
-        self.0 > 10
+        self.0 >= 10
     }
",
    ),
    (
        "removed unused let",
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,4 +3,3 @@ impl N {
     pub fn big(&self) -> bool {
-        let _limit = 10;
-        self.0 > 10
+        self.0 >= 10
     }
",
    ),
];

/// An old tail over several lines, or beside a removed comment, that returns
/// `true` at 10 as the new tail does, with what the reading must be.
const OLD_TAIL_AGREES_AT_TEN: [(&str, &str, ExposureClass); 5] = [
    (
        "comment and signature change above an agreeing tail",
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,4 +3,3 @@ impl N {
-    pub fn big(self: &Self) -> bool {
-        // More than nine.
-        self.0 > 9
+    pub fn big(&self) -> bool {
+        self.0 >= 10
     }
",
        ExposureClass::PropagationUnknown,
    ),
    (
        "comment above an agreeing tail",
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,4 +3,3 @@ impl N {
     pub fn big(&self) -> bool {
-        // More than nine.
-        self.0 > 9
+        self.0 >= 10
     }
",
        ExposureClass::WeaklyExposed,
    ),
    (
        "if over lines",
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,7 +3,3 @@ impl N {
     pub fn big(&self) -> bool {
-        if self.0 == 10 {
-            true
-        } else {
-            self.0 > 10
-        }
+        self.0 >= 10
     }
",
        ExposureClass::PropagationUnknown,
    ),
    (
        "match over lines",
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,6 +3,3 @@ impl N {
     pub fn big(&self) -> bool {
-        match self.0 {
-            10 => true,
-            _ => self.0 > 10,
-        }
+        self.0 >= 10
     }
",
        ExposureClass::PropagationUnknown,
    ),
    (
        "block over lines",
        "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -3,6 +3,3 @@ impl N {
     pub fn big(&self) -> bool {
-        {
-            let q = self.0 + 1;
-            q > 10
-        }
+        self.0 >= 10
     }
",
        ExposureClass::PropagationUnknown,
    ),
];

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn with_patch(patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-removed-branch-tail-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"removed-branch-tail\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), AFTER)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), patch)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn tail_finding(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut tail = output.findings.into_iter().filter(|finding| {
            finding.probe.family == ProbeFamily::ReturnValue
                && finding.probe.location.line == 4
                && finding.probe.expression == "self.0 >= 10"
        });
        match (tail.next(), tail.next()) {
            (Some(finding), None) => Ok(finding),
            other => Err(format!(
                "premise: exactly one return_value finding for `self.0 >= 10` on line 4, got {other:?}"
            )),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn class_of(patch: &str) -> Result<(ExposureClass, Finding), String> {
    let finding = TempRepo::with_patch(patch)?.tail_finding()?;
    Ok((finding.class.clone(), finding))
}

#[test]
fn a_tail_change_beside_a_removed_early_return_or_let_is_not_exposed() -> Result<(), String> {
    for (label, patch) in [
        ("removed early return", REMOVED_EARLY_RETURN),
        ("removed let", REMOVED_LET),
    ] {
        let (class, finding) = class_of(patch)?;
        assert_eq!(
            class,
            ExposureClass::PropagationUnknown,
            "{label}: the old owner's return is not established: {finding:?}"
        );
        assert!(
            finding
                .ripr
                .propagate
                .summary
                .contains("whole_body_tail_unpaired"),
            "{label}: names the reason: {}",
            finding.ripr.propagate.summary
        );
    }
    Ok(())
}

#[test]
fn a_tail_only_change_keeps_its_exposed_reading() -> Result<(), String> {
    let (class, finding) = class_of(TAIL_ONLY)?;
    assert_eq!(class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_tail_change_beside_removed_lines_that_cannot_return_keeps_its_credit() -> Result<(), String> {
    for (label, patch) in REMOVED_INERT_LINES {
        let (class, finding) = class_of(patch)?;
        assert_eq!(
            class,
            ExposureClass::Exposed,
            "{label}: the old owner returned its old tail: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn an_old_tail_that_agrees_at_the_tested_input_is_not_exposed() -> Result<(), String> {
    for (label, patch, expected) in OLD_TAIL_AGREES_AT_TEN {
        let (class, finding) = class_of(patch)?;
        assert_eq!(
            class, expected,
            "{label}: the test passes on both versions: {finding:?}"
        );
    }
    Ok(())
}
