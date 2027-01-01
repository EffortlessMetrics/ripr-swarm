//! End-to-end pin: a returned boundary comparison is not credited through an
//! owner call whose compared argument ripr does not read (#18858).
//!
//! `qty >= 10` to `qty > 10` changes the result at `qty == 10` alone. A test
//! that passes `*q` after `let q = &11;`, or a table row name the loop body
//! rebinds, calls the owner at one definite value no input row carries. The
//! real test passes on both versions at 11, so the return-value reading must
//! not say `exposed`; it reads the boundary input as unresolved.
//!
//! Controls: a literal, a `let`-bound literal and a table row at the
//! boundary keep `exposed`; a readable input off the boundary keeps its
//! named gap; a readable boundary call beside an unread one keeps `exposed`;
//! and an arithmetic change, which differs at nearly every input, keeps the
//! ordinary return-value reading for the same unread argument.

#![cfg(feature = "lang-rust")]

use ripr::domain::ProbeFamily;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = "[package]\nname = \"shape\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n[workspace]\n";

const BOUNDARY: (&str, &str) = ("    qty >= 10", "    qty > 10");

struct Fixture(PathBuf);

impl Fixture {
    fn create(lib: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-unread-boundary-argument-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        let fixture = Self(root);
        fixture.write("Cargo.toml", MANIFEST)?;
        fixture.write("src/lib.rs", lib)?;
        Ok(fixture)
    }

    fn write(&self, relative: &str, contents: &str) -> Result<(), String> {
        std::fs::write(self.0.join(relative), contents)
            .map_err(|error| format!("write {relative}: {error}"))
    }

    /// The `return_value` finding on the changed line.
    fn return_value_finding(&self, lib: &str, (old, new): (&str, &str)) -> Result<Finding, String> {
        let changed = lib.replacen(old, new, 1);
        if changed == lib {
            return Err(format!("setup: `{old}` missing from the fixture"));
        }
        self.write("src/lib.rs", &changed)?;
        let line = changed
            .lines()
            .position(|line| line == new)
            .ok_or_else(|| format!("setup: `{new}` is not a whole line"))?
            + 1;
        let diff = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{old}\n+{new}\n"
        );
        self.write("change.diff", &diff)?;
        let output = check_workspace(CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("change.diff")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let on_line: Vec<&Finding> = output
            .findings
            .iter()
            .filter(|finding| path_ends_with(&finding.probe.location.file, "src/lib.rs"))
            .filter(|finding| finding.probe.location.line == line)
            .filter(|finding| finding.probe.family == ProbeFamily::ReturnValue)
            .collect();
        match on_line.as_slice() {
            [finding] => Ok((*finding).clone()),
            other => Err(format!(
                "setup: expected one return_value finding on src/lib.rs:{line}, got {}",
                other.len()
            )),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn path_ends_with(path: &Path, suffix: &str) -> bool {
    path.to_string_lossy().replace('\\', "/").ends_with(suffix)
}

fn lib(owner_body: &str, test_body: &str) -> String {
    format!(
        "pub fn over(qty: u32) -> bool {{\n{owner_body}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn table() {{\n{test_body}    }}\n}}\n"
    )
}

/// The class and infection summary of the boundary edit under `test_body`.
fn boundary_reading(test_body: &str) -> Result<(String, String), String> {
    let source = lib(BOUNDARY.0, test_body);
    let fixture = Fixture::create(&source)?;
    let finding = fixture.return_value_finding(&source, BOUNDARY)?;
    Ok((
        finding.class.as_str().to_string(),
        finding.ripr.infect.summary.clone(),
    ))
}

fn assert_unresolved(test_body: &str, argument: &str) -> Result<(), String> {
    let (class, infect) = boundary_reading(test_body)?;
    if class != "infection_unknown" {
        return Err(format!(
            "an unread `{argument}` must not be credited: class={class} infect={infect}\n{test_body}"
        ));
    }
    let named = format!("passes `qty` an argument (`{argument}`) whose value ripr does not read");
    if !infect.contains(&named) {
        return Err(format!(
            "the summary must name the unread argument: {infect}"
        ));
    }
    Ok(())
}

fn assert_class(test_body: &str, expected: &str) -> Result<(), String> {
    let (class, infect) = boundary_reading(test_body)?;
    if class == expected {
        Ok(())
    } else {
        Err(format!(
            "expected {expected}, got {class}: {infect}\n{test_body}"
        ))
    }
}

// ---- the #18858 cases: the real test passes on both versions ----

#[test]
fn dereferenced_reference_binding_is_not_credited() -> Result<(), String> {
    assert_unresolved(
        "        let q = &11;\n        assert_eq!(over(*q), true);\n",
        "*q",
    )
}

#[test]
fn table_row_name_rebound_in_the_loop_body_is_not_credited() -> Result<(), String> {
    // #21148: the rebound `let q = 11` is read, and `over(11)` is the same on
    // both versions, so the test cannot notice the change. It is never
    // `exposed`.
    let test_body = "        for (q, e) in [(10, true), (12, true)] {\n            let q = 11;\n            assert_eq!(over(q), e);\n        }\n";
    let (class, infect) = boundary_reading(test_body)?;
    if class != "weakly_exposed" {
        return Err(format!(
            "a rebound `q` read as 11 must read weakly_exposed: class={class} infect={infect}\n{test_body}"
        ));
    }
    if !infect.contains("evaluate to the same value") {
        return Err(format!(
            "the summary must say both versions agree at the read input: {infect}"
        ));
    }
    Ok(())
}

#[test]
fn table_row_name_rebound_to_a_computed_value_is_not_credited() -> Result<(), String> {
    assert_unresolved(
        "        for (q, e) in [(10, true), (12, true)] {\n            let q = q + 1;\n            assert_eq!(over(q), e);\n        }\n",
        "q",
    )
}

#[test]
fn field_index_and_cast_of_a_binding_are_not_credited() -> Result<(), String> {
    assert_unresolved(
        "        struct P {\n            q: u32,\n        }\n        let p = P { q: 11 };\n        assert_eq!(over(p.q), true);\n",
        "p.q",
    )?;
    assert_unresolved(
        "        let q = [11u32];\n        assert_eq!(over(q[0]), true);\n",
        "q[0]",
    )?;
    // When every owner call passes a cast argument, #19523's reading speaks
    // first, with its own wording; the class is the same.
    let (class, infect) =
        boundary_reading("        let q = 11u64;\n        assert_eq!(over(q as u32), true);\n")?;
    assert_eq!(class, "infection_unknown", "{infect}");
    assert!(
        infect.contains("a cast argument ripr does not resolve (for example `over(q as u32)`)"),
        "{infect}"
    );
    Ok(())
}

#[test]
fn binding_copied_out_of_a_reference_is_not_credited() -> Result<(), String> {
    assert_unresolved(
        "        let r = &11;\n        let q = *r;\n        assert_eq!(over(q), true);\n",
        "q",
    )
}

/// #7990: a raw string holding the POSIX shell quote idiom is one unit. Read
/// as plain quotes it left the call unclosed, so the call was dropped and the
/// #19523 cast refusal went with it.
#[test]
fn a_raw_string_argument_keeps_the_cast_refusal_on_its_owner_call() -> Result<(), String> {
    for note in [r##"r#"'"'"'"#"##, r##"r#"'it'"'"'s'"#"##] {
        let source = format!(
            "pub fn over(qty: u32, _note: &str) -> bool {{\n{}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn table() {{\n        assert_eq!(over(-1i64 as u32, {note}), true);\n    }}\n}}\n",
            BOUNDARY.0
        );
        let fixture = Fixture::create(&source)?;
        let finding = fixture.return_value_finding(&source, BOUNDARY)?;
        let infect = &finding.ripr.infect.summary;
        assert_eq!(finding.class.as_str(), "infection_unknown", "{infect}");
        assert!(
            infect.contains("a cast argument ripr does not resolve"),
            "`{note}` dropped the owner call: {infect}"
        );
    }
    Ok(())
}

// ---- controls: readable inputs keep their reading ----

#[test]
fn literal_and_let_bound_boundary_inputs_stay_exposed() -> Result<(), String> {
    assert_class("        assert_eq!(over(10), true);\n", "exposed")?;
    assert_class(
        "        let q = 10;\n        assert_eq!(over(q), true);\n",
        "exposed",
    )
}

#[test]
fn table_row_at_the_boundary_stays_exposed() -> Result<(), String> {
    assert_class(
        "        for (q, e) in [(10, true), (12, true)] {\n            assert_eq!(over(q), e);\n        }\n",
        "exposed",
    )
}

#[test]
fn readable_input_off_the_boundary_keeps_its_named_gap() -> Result<(), String> {
    let (class, infect) =
        boundary_reading("        let q = 11;\n        assert_eq!(over(q), true);\n")?;
    if class == "weakly_exposed" && !infect.contains("does not read") {
        Ok(())
    } else {
        Err(format!(
            "expected the missing-boundary gap, got {class}: {infect}"
        ))
    }
}

#[test]
fn readable_boundary_call_beside_an_unread_one_stays_exposed() -> Result<(), String> {
    assert_class(
        "        assert_eq!(over(10), true);\n        let r = &11;\n        assert_eq!(over(*r), true);\n",
        "exposed",
    )
}

/// `qty * 2 > 5` to `qty * 3 > 5` is no boundary-only edit of one comparison
/// family on one left operand, so the unread argument does not withhold the
/// ordinary return-value reading.
#[test]
fn non_boundary_edit_keeps_the_return_value_reading() -> Result<(), String> {
    let edit = ("    qty * 2 > 5", "    qty * 3 > 5");
    let source = lib(
        edit.0,
        "        let q = &11;\n        assert_eq!(over(*q), true);\n",
    );
    let fixture = Fixture::create(&source)?;
    let finding = fixture.return_value_finding(&source, edit)?;
    if finding.ripr.infect.summary.contains("does not read") {
        return Err(format!(
            "the unread-argument reading is for boundary-only edits: {}",
            finding.ripr.infect.summary
        ));
    }
    Ok(())
}
