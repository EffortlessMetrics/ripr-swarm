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

/// #19572: the real values are 5 then 3, so a pin of 5 passes before and
/// fails after. Main's mixed reading refused it; the whole-old-owner proof
/// now credits it when siblings are shorthand parameters pinned to the call
/// and every old `let` provably runs.
#[test]
fn a_pin_of_the_old_value_main_refused_is_credited_when_the_whole_old_owner_passes()
-> Result<(), String> {
    assert_eq!(
        class(("let k = 5;", "k"), ("let k = 2;", "k + 1"), 5)?,
        ExposureClass::Exposed
    );
    // Old 1 + 4 = 5, new 3: another honest whole-old-owner credit.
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
    // The credit rests on the pin's grip on the new line, not on telling the
    // old value from the new one (pre-existing policy, recorded in the spec).
    assert_eq!(mixed, ExposureClass::Exposed);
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

/// Review of #19190 (round 2): the old field line names `j`, a `let` only the
/// old owner has, and the diff does not show the old owner. The mixed reading
/// fails too (`j` is unbound in the new owner), so the refusal cannot key on
/// it: before `1 + 1` and after `2` are both 2, and pin 9 fails on both.
#[test]
fn an_old_only_let_on_an_unshown_old_owner_is_refused() -> Result<(), String> {
    for pinned in [9, 2] {
        assert_eq!(
            class_unequal(("let j = 1;", "j + 1"), "k", pinned)?,
            ExposureClass::WeaklyExposed,
            "pin {pinned}"
        );
    }
    Ok(())
}

/// The class of the `minor:` field for `k + 1` -> `k` under an unchanged
/// `let k = 2;`, when the diff also inserts `inserted` after `patch,`
/// (after the field line, which the reader never reads past).
fn class_with_later_insertion(inserted: &str, pinned: u64) -> Result<ExposureClass, String> {
    let lib = source("let k = 2;", "k", &pin(pinned)).replacen(
        "        patch,\n",
        &format!("        patch,\n{inserted}\n"),
        1,
    );
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,7 +8,8 @@ pub struct Version {{
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {{
     let k = 2;
     Version {{
         major,
-        minor: k + 1,
+        minor: k,
         patch,
+{inserted}
     }}
"
    );
    let repo = TempRepo::create(&lib, &patch)?;
    let field = repo.field()?;
    assert_eq!(
        field.probe.expression, "minor: k",
        "premise: the subject is the changed field line: {field:?}"
    );
    Ok(field.class)
}

/// Review of #19190 (round 2): a line inserted after the field line leaves
/// the owner's prefix (signature and earlier `let`s) exact, so the old value
/// (3) is still credited as main credits it, and a pin neither version
/// computes (7) is still refused.
#[test]
fn a_line_inserted_after_the_field_keeps_the_exact_reading() -> Result<(), String> {
    for inserted in ["        // note", ""] {
        assert_eq!(
            class_with_later_insertion(inserted, 3)?,
            ExposureClass::Exposed,
            "inserted {inserted:?}"
        );
        assert_eq!(
            class_with_later_insertion(inserted, 7)?,
            ExposureClass::WeaklyExposed,
            "inserted {inserted:?}"
        );
    }
    Ok(())
}

/// Review of #19190 (round 3): a pure deletion above the field line. The
/// parser places the removed `let k = k + 4;` at the next new line, inside
/// the prefix, where nothing pairs it, so the old owner is not shown. Real
/// values: old `(1 + 4)` = 5, new `1 + 2` = 3. The mixed reading (old field
/// line through the new owner) gives 1, a value neither version computes;
/// no pin may be credited, the honest 5 and 3 included (safe over-refusal).
#[test]
fn a_deleted_let_above_the_field_refuses_every_pin() -> Result<(), String> {
    for pinned in [1, 5, 3] {
        let lib = source("let k = 1;", "k + 2", &pin(pinned));
        let patch = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,8 +8,7 @@ pub struct Version {
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {
     let k = 1;
-    let k = k + 4;
     Version {
         major,
-        minor: k,
+        minor: k + 2,
         patch,
     }
";
        let repo = TempRepo::create(&lib, patch)?;
        let field = repo.field()?;
        assert_eq!(
            field.probe.expression, "minor: k + 2",
            "premise: the subject is the changed field line: {field:?}"
        );
        assert_eq!(field.class, ExposureClass::WeaklyExposed, "pin {pinned}");
    }
    Ok(())
}

/// Runs `patch` against the new `lib` and returns the class of the `minor:`
/// field finding on `line`, after checking its expression is `expression`.
fn class_of(
    lib: &str,
    patch: &str,
    line: usize,
    expression: &str,
) -> Result<ExposureClass, String> {
    let repo = TempRepo::create(lib, patch)?;
    let field = repo.field_at(line)?;
    assert_eq!(
        field.probe.expression, expression,
        "premise: the subject is the changed field line: {field:?}"
    );
    Ok(field.class)
}

/// Review of #19190 (Devin, round 4): the old initializer was wrapped
/// (`minor: k` over `+ 4,`) and the diff pairs its first line with the new
/// field line. Real values: old `1 + 4` = 5, new `3 + 2` = 5. Reading only
/// the old first line through the old `let` gives 1, so a pin of 1, which
/// fails on both versions, looked like the old value. The rebuilt old line
/// must end its initializer, or the pin is refused; the mixed reading (3)
/// is refused too.
#[test]
fn a_wrapped_old_initializer_is_not_read_as_the_old_value() -> Result<(), String> {
    for pinned in [1, 3] {
        let lib = source("let k = 3;", "k + 2", &pin(pinned)).replacen(
            "        minor: k + 2,\n",
            "        minor: k + 2,\n        // note\n",
            1,
        );
        let patch = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,8 +8,8 @@ pub struct Version {
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {
-    let k = 1;
+    let k = 3;
     Version {
         major,
-        minor: k
-            + 4,
+        minor: k + 2,
+        // note
         patch,
     }
";
        assert_eq!(
            class_of(&lib, patch, 12, "minor: k + 2")?,
            ExposureClass::WeaklyExposed,
            "pin {pinned}"
        );
    }
    Ok(())
}

/// Review of #19190 (Devin, round 4): a comment added directly under the
/// changed field joins its replacement block (one line removed, two added),
/// which pairs nothing by position. The block's one removed line is still
/// the field's old line and the comment sits after the field line, so the
/// exact reading holds: 3 (old) is credited, 7 (neither) is refused.
#[test]
fn a_comment_added_directly_under_the_field_keeps_the_exact_reading() -> Result<(), String> {
    for (pinned, expected) in [
        (3, ExposureClass::Exposed),
        (7, ExposureClass::WeaklyExposed),
    ] {
        let lib = source("let k = 2;", "k", &pin(pinned)).replacen(
            "        minor: k,\n",
            "        minor: k,\n        // note\n",
            1,
        );
        let patch = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,7 +8,8 @@ pub struct Version {
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {
     let k = 2;
     Version {
         major,
-        minor: k + 1,
+        minor: k,
+        // note
         patch,
     }
";
        assert_eq!(
            class_of(&lib, patch, 12, "minor: k")?,
            expected,
            "pin {pinned}"
        );
    }
    Ok(())
}

/// Review of #19190 (Devin, round 4): a comment deleted directly above the
/// unchanged signature is placed by the diff at the signature line, but it
/// was never part of the owner. The exact reading holds: 3 (old) is
/// credited, 7 (neither) is refused.
#[test]
fn a_comment_deleted_above_the_signature_keeps_the_exact_reading() -> Result<(), String> {
    for (pinned, expected) in [
        (3, ExposureClass::Exposed),
        (7, ExposureClass::WeaklyExposed),
    ] {
        let lib = source("let k = 2;", "k", &pin(pinned));
        let patch = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -7,9 +7,8 @@ pub struct Version {
\x20
-// Constructor.
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {
     let k = 2;
     Version {
         major,
-        minor: k + 1,
+        minor: k,
         patch,
     }
";
        assert_eq!(
            class_of(&lib, patch, 12, "minor: k")?,
            expected,
            "pin {pinned}"
        );
    }
    Ok(())
}

/// Review of #19190 (round 5): the wrapped old initializer names `k`, a
/// `let` the new owner renamed to `j`, so the mixed reading does not exist
/// either. The old owner is shown (both blocks are even) but its field line
/// does not hold the whole old initializer, so the pin is refused rather
/// than credited for lack of a reading. Real values: old 5, new 5.
#[test]
fn a_wrapped_old_initializer_over_a_renamed_let_is_refused() -> Result<(), String> {
    for pinned in [1, 3, 9] {
        let lib = source("let j = 3;", "j + 2", &pin(pinned)).replacen(
            "        minor: j + 2,\n",
            "        minor: j + 2,\n        // note\n",
            1,
        );
        let patch = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,8 +8,8 @@ pub struct Version {
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {
-    let k = 1;
+    let j = 3;
     Version {
         major,
-        minor: k
-            + 4,
+        minor: j + 2,
+        // note
         patch,
     }
";
        assert_eq!(
            class_of(&lib, patch, 12, "minor: j + 2")?,
            ExposureClass::WeaklyExposed,
            "pin {pinned}"
        );
    }
    Ok(())
}

/// Review of #19190 (round 6): the old signature took a fourth parameter, so
/// the test's three-argument call cannot compile against the old version.
/// The exact old owner cannot run the call; a pin the new version (2 + 3)
/// misses (9) fails on both versions and is refused, as main's mixed reading
/// refused it. The new value (5) is still credited.
#[test]
fn an_old_signature_the_call_does_not_fit_refuses_a_pin_the_new_version_misses()
-> Result<(), String> {
    for (pinned, expected) in [
        (9, ExposureClass::WeaklyExposed),
        (5, ExposureClass::Exposed),
    ] {
        let lib = source("let k = 2;", "k + patch", &pin(pinned));
        let patch = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,7 +8,7 @@ pub struct Version {
-pub fn version(major: u64, minor: u64, patch: u64, scale: u64) -> Version {
+pub fn version(major: u64, minor: u64, patch: u64) -> Version {
     let k = 2;
     Version {
         major,
-        minor: k + 1,
+        minor: k + patch,
         patch,
     }
";
        assert_eq!(
            class_of(&lib, patch, 12, "minor: k + patch")?,
            expected,
            "pin {pinned}"
        );
    }
    Ok(())
}

/// Review of #19190 (round 6): the old `let k = minor - 5;` underflows `u64`
/// for `version(1, 2, 3)`, so the old version panics on the call. A pin the
/// new version (3) misses (9) fails on both and is refused; the new value
/// is still credited.
#[test]
fn an_old_version_that_panics_on_the_call_refuses_a_pin_the_new_version_misses()
-> Result<(), String> {
    assert_eq!(
        class(
            ("let k = minor - 5;", "k + 10"),
            ("let k = minor;", "k + 1"),
            9
        )?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class(
            ("let k = minor - 5;", "k + 10"),
            ("let k = minor;", "k + 1"),
            3
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// Review of #19190 (round 7): the old owner's unchanged `let j = minor - 5;`
/// underflows `u64` for `version(1, 2, 3)`, so the old version panics, though
/// the field never names `j`. Old field `k + 1` under `let k = 1;` reads 2,
/// the pin; new is 5. A pin of 2 fails on both versions and is refused; the
/// new value 5 is still credited.
#[test]
fn an_old_let_that_panics_off_the_field_path_refuses_a_missed_pin() -> Result<(), String> {
    for (pinned, expected) in [
        (2, ExposureClass::WeaklyExposed),
        (5, ExposureClass::Exposed),
    ] {
        let lib = source("let j = minor - 5;\n    let k = 5;", "k", &pin(pinned));
        let patch = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,8 +8,8 @@ pub struct Version {
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {
     let j = minor - 5;
-    let k = 1;
+    let k = 5;
     Version {
         major,
-        minor: k + 1,
+        minor: k,
         patch,
     }
";
        assert_eq!(
            class_of(&lib, patch, 13, "minor: k")?,
            expected,
            "pin {pinned}"
        );
    }
    Ok(())
}

/// The diff of review round 8: `let k = 1;` -> `let k = 5;` and
/// `minor: k + 1,` -> `minor: k,` (old 2, new 5), with `major` initialized
/// by `major_init` on both sides and the test's assertion `assertion`.
fn class_round_8(major_init: &str, assertion: &str) -> Result<ExposureClass, String> {
    let lib = source("let k = 5;", "k", assertion).replacen(
        "        major,\n",
        &format!("        {major_init}\n"),
        1,
    );
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,7 +8,7 @@ pub struct Version {{
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {{
-    let k = 1;
+    let k = 5;
     Version {{
         {major_init}
-        minor: k + 1,
+        minor: k,
         patch,
     }}
"
    );
    class_of(&lib, &patch, 12, "minor: k")
}

/// #19572 / review round 8: crediting a pin main refused needs every sibling
/// pinned to the call's arguments; wrong or panicking siblings stay refused.
#[test]
fn an_old_value_pin_main_refused_stays_refused_whatever_the_siblings() -> Result<(), String> {
    let wrong_sibling = "assert_eq!(version(1, 2, 3), Version { major: 9, minor: 2, patch: 3 });";
    assert_eq!(
        class_round_8("major,", wrong_sibling)?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class_round_8("major: minor - 5,", &pin(2))?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(class_round_8("major,", &pin(2))?, ExposureClass::Exposed);
    Ok(())
}

/// Review of #19190 (round 9): an old `let major = minor;` that shadows the
/// shorthand sibling `major,` (the old version returns major 2, so a pin of
/// major 1 fails there), and an old literal opener other than the new one
/// (`Raw {`), which is not the value the test observes. Main's mixed reading
/// refuses both pins, and both stay refused.
#[test]
fn a_shadowing_old_let_or_a_changed_opener_stays_refused() -> Result<(), String> {
    let shadowing = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,7 +8,7 @@ pub struct Version {
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {
-    let major = minor;
+    let k = 5;
     Version {
         major,
-        minor: major,
+        minor: k,
         patch,
     }
";
    let lib = source("let k = 5;", "k", &pin(2));
    assert_eq!(
        class_of(&lib, shadowing, 12, "minor: k")?,
        ExposureClass::WeaklyExposed
    );
    let opener = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,7 +8,7 @@ pub struct Version {
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {
-    let k = 1;
-    Raw {
+    let k = 5;
+    Version {
         major,
-        minor: k + 1,
+        minor: k,
         patch,
     }
";
    assert_eq!(
        class_of(&lib, opener, 12, "minor: k")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

/// Review of #19190 (round 10): a statement literal before the returned one
/// (`touch(Pair { major, patch });`) must not stand in for it. The returned
/// literal computes `major: major + 1` (2 for argument 1), so a pin of major
/// 1 fails on both versions, and main's mixed reading refuses it. The
/// returned `major,` also stays refused, as on main: a missed credit.
#[test]
fn a_statement_literal_before_the_returned_one_stays_refused() -> Result<(), String> {
    for (major_init, expected) in [
        ("major: major + 1,", ExposureClass::WeaklyExposed),
        ("major,", ExposureClass::WeaklyExposed),
    ] {
        let lib = format!(
            "#[derive(Debug, PartialEq)]
pub struct Version {{
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}}

pub struct Pair {{
    pub major: u64,
    pub patch: u64,
}}

fn touch(_: Pair) {{}}

pub fn version(major: u64, minor: u64, patch: u64) -> Version {{
    let k = 5;
    touch(Pair {{
        major,
        patch,
    }});
    Version {{
        {major_init}
        minor: k,
        patch,
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn builds_version() {{
        {}
    }}
}}
",
            pin(2)
        );
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -15,12 +15,12 @@ fn touch(_: Pair) {{}}
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {{
-    let k = 1;
+    let k = 5;
     touch(Pair {{
         major,
         patch,
     }});
     Version {{
         {major_init}
-        minor: k + 1,
+        minor: k,
         patch,
     }}
"
        );
        assert_eq!(
            class_of(&lib, &patch, 23, "minor: k")?,
            expected,
            "major {major_init}"
        );
    }
    Ok(())
}

/// #19572 / review round 11: every old `let` must provably run; out-of-subset
/// or overflowing literal-only `let`s keep the refusal.
#[test]
fn an_old_value_pin_main_refused_stays_refused_whatever_the_old_lets() -> Result<(), String> {
    for (unchanged, expected) in [
        (
            "let j = major.checked_sub(5).unwrap();",
            ExposureClass::WeaklyExposed,
        ),
        ("let j = major + 5;", ExposureClass::Exposed),
    ] {
        let lib = source(&format!("{unchanged}\n    let k = 5;"), "k", &pin(2));
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,8 +8,8 @@ pub struct Version {{
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {{
     {unchanged}
-    let k = 1;
+    let k = 5;
     Version {{
         major,
-        minor: k + 1,
+        minor: k,
         patch,
     }}
"
        );
        assert_eq!(
            class_of(&lib, &patch, 13, "minor: k")?,
            expected,
            "{unchanged}"
        );
    }
    Ok(())
}

/// #19572 / review round 12: `i32::MIN % -1` in a prefix `let` (#19571) does
/// not prove the old version runs.
#[test]
fn an_old_let_with_min_remainder_by_minus_one_stays_refused() -> Result<(), String> {
    let lib = source("let k = 5;", "k", &pin(2));
    let patch = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,8 +8,7 @@ pub struct Version {
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {
-    let k = 1;
-    let j = -2147483648 % -1;
+    let k = 5;
     Version {
         major,
-        minor: k + 1,
+        minor: k,
         patch,
     }
";
    assert_eq!(
        class_of(&lib, patch, 12, "minor: k")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

/// #19572 / review round 12: a prefix `let` chain typed by context (`i32`)
/// that reaches `MIN % -1` is not proof every old `let` provably runs, even
/// when the alias text names identifiers.
#[test]
fn an_old_literal_alias_chain_to_min_remainder_by_minus_one_stays_refused() -> Result<(), String> {
    let lib = source("let k = 5;", "k", &pin(2));
    let patch = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,12 +8,7 @@ pub struct Version {
 pub fn version(major: u64, minor: u64, patch: u64) -> Version {
-    let a = 1;
-    let b = a - 2147483647 - 2;
-    let j = b % (a - 2);
-    let k = 1;
+    let k = 5;
     Version {
         major,
-        minor: k + 1,
+        minor: k,
         patch,
     }
";
    assert_eq!(
        class_of(&lib, patch, 12, "minor: k")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}
