//! Public-path controls for #19190: the closed whole-value field reader must
//! not mix the old field line with the new definition's earlier `let`s.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// `src/lib.rs` in its new state: `let_line` on line 9, `field` initializer
/// on line 12.
fn source(let_line: &str, field: &str, assertion: &str) -> String {
    format!(
        "#[derive(Debug, PartialEq)]
pub struct Version {{
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}}

pub fn version(major: u64, minor: u64, patch: u64) -> Version {{
    {let_line}
    Version {{
        major,
        minor: {field},
        patch,
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn builds_version() {{
        {assertion}
    }}
}}
"
    )
}

/// The diff from (`old_let`, `old_field`) to (`new_let`, `new_field`);
/// `None` leaves that line unchanged context.
fn diff(old: (&str, &str), new: (&str, &str)) -> String {
    let line = |old: &str, new: &str, indent: &str| {
        if old == new {
            format!(" {indent}{new}\n")
        } else {
            format!("-{indent}{old}\n+{indent}{new}\n")
        }
    };
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,7 +8,7 @@ pub struct Version {{
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {{
{}     Version {{
         major,
{}         patch,
     }}
",
        line(old.0, new.0, "    "),
        line(
            &format!("minor: {},", old.1),
            &format!("minor: {},", new.1),
            "        "
        ),
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-closed-reader-mixed-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"mixed\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
        std::fs::write(root.join("diff.patch"), patch).map_err(|error| error.to_string())?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        Ok(check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?
        .findings)
    }

    /// The field-construction finding on the `minor:` line 12.
    fn field(&self) -> Result<Finding, String> {
        self.field_at(12)
    }

    /// The field-construction finding on the `minor:` line `line`.
    fn field_at(&self, line: usize) -> Result<Finding, String> {
        let mut fields = self.findings()?.into_iter().filter(|finding| {
            finding.probe.family == ProbeFamily::FieldConstruction
                && finding.probe.location.line == line
                && finding.probe.expression.contains("minor")
        });
        match (fields.next(), fields.next()) {
            (Some(finding), None) => Ok(finding),
            other => Err(format!("premise: one field finding on line 12: {other:?}")),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn pin(minor: u64) -> String {
    format!("assert_eq!(version(1, 2, 3), Version {{ major: 1, minor: {minor}, patch: 3 }});")
}

/// The class of the `minor:` field finding for a diff from (`let`, field) to
/// the new pair, after asserting the let line is itself a changed subject.
fn class(old: (&str, &str), new: (&str, &str), pinned: u64) -> Result<ExposureClass, String> {
    let repo = TempRepo::create(&source(new.0, new.1, &pin(pinned)), &diff(old, new))?;
    let field = repo.field()?;
    assert_eq!(
        field.probe.expression,
        format!("minor: {}", new.1),
        "premise: the subject is the changed field line: {field:?}"
    );
    Ok(field.class)
}

/// #19190: the real values are 5 then 3, so a pin of 5 passes before and
/// fails after. Reading the old field line through the new `let k = 2;`
/// computed 2, matched neither version and refused the credit.
#[test]
fn a_pin_of_the_old_value_is_exposed_when_an_earlier_let_also_changed() -> Result<(), String> {
    assert_eq!(
        class(("let k = 5;", "k"), ("let k = 2;", "k + 1"), 5)?,
        ExposureClass::Exposed
    );
    // Old 1 + 4 = 5, new 3.
    assert_eq!(
        class(("let k = 1;", "k + 4"), ("let k = 3;", "k"), 5)?,
        ExposureClass::Exposed
    );
    // The new value is pinned: 3 fails before and passes after.
    assert_eq!(
        class(("let k = 5;", "k"), ("let k = 2;", "k + 1"), 3)?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// A pin neither real version computes still fails on both and stays refused
/// with the earlier `let` changed, as it does with the `let` unchanged.
#[test]
fn a_pin_neither_version_computes_stays_refused_with_an_earlier_let_changed() -> Result<(), String>
{
    assert_eq!(
        class(("let k = 1;", "k + 1"), ("let k = 2;", "k"), 9)?,
        ExposureClass::WeaklyExposed
    );
    // Control: the field is the only change.
    assert_eq!(
        class(("let k = 2;", "k + 1"), ("let k = 2;", "k"), 7)?,
        ExposureClass::WeaklyExposed
    );
    // Control: the old value of the single-line change is credited.
    assert_eq!(
        class(("let k = 2;", "k + 1"), ("let k = 2;", "k"), 3)?,
        ExposureClass::Exposed
    );
    // The mixed value (old field line through the new `let`) is 3, which
    // neither real version (2 and 2) computes.
    assert_eq!(
        class(("let k = 1;", "k + 1"), ("let k = 2;", "k"), 3)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

/// The issue's shape: both versions are 2, so no pin can tell them apart. The
/// closed reader never decides this direction (it only refuses a pin neither
/// version computes), so the class is the one an equal single-line rewrite
/// gets, mixed or not; reading the old `let` leaves it unchanged.
#[test]
fn an_equal_valued_rewrite_is_classed_as_the_single_line_equal_rewrite() -> Result<(), String> {
    let mixed = class(("let k = 1;", "k + 1"), ("let k = 2;", "k"), 2)?;
    let single = class(("let k = 2;", "k * 1"), ("let k = 2;", "k"), 2)?;
    assert_eq!(mixed, single);
    Ok(())
}

/// The unequal-count diff of #19190's review: the old owner has one `let` and
/// the new one two, so the diff does not show the old owner exactly. The new
/// file has `let k = 2;` and `let _unused = 0;` above the field (line 13).
fn class_unequal(old: (&str, &str), new_field: &str, pinned: u64) -> Result<ExposureClass, String> {
    let lib = source("let k = 2;\n    let _unused = 0;", new_field, &pin(pinned));
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,7 +8,8 @@ pub struct Version {{
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {{
-    {}
+    let k = 2;
+    let _unused = 0;
     Version {{
         major,
-        minor: {},
+        minor: {new_field},
         patch,
     }}
",
        old.0, old.1,
    );
    let repo = TempRepo::create(&lib, &patch)?;
    let field = repo.field_at(13)?;
    assert_eq!(
        field.probe.expression,
        format!("minor: {new_field}"),
        "premise: the subject is the changed field line: {field:?}"
    );
    Ok(field.class)
}

/// The old owner is not shown (3 added lines, 2 removed): the closed reading,
/// the gate's only refusal, cannot be formed from one version. Neither real
/// value (before `1 + 1`, after `2`: both 2) is pinned by 9, 1 or 3, and 3 is
/// what the old field line reads through the new `let`. None may be credited.
#[test]
fn an_unshown_old_owner_refuses_every_pin_of_the_field() -> Result<(), String> {
    for pinned in [9, 1, 3] {
        assert_eq!(
            class_unequal(("let k = 1;", "k + 1"), "k", pinned)?,
            ExposureClass::WeaklyExposed,
            "pin {pinned}"
        );
    }
    // Pin 2 holds on both versions (equal values): not credited either.
    assert_eq!(
        class_unequal(("let k = 1;", "k + 1"), "k", 2)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

/// By design: an honest pin loses its credit when the diff does not show the
/// old owner (before real 5, after real 3, pin 5). A missed credit is the
/// safe direction.
#[test]
fn an_honest_pin_on_an_unshown_old_owner_is_not_credited() -> Result<(), String> {
    assert_eq!(
        class_unequal(("let k = 5;", "k"), "k + 1", 5)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}
