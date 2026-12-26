//! #17430: a changed `let` whose binding is exactly one element of the
//! owner's tuple-literal tail is evaluated like a whole-binding return
//! (RIPR-SPEC-0357). An exact tuple equality on the owner call that differs
//! at that element reads `exposed`; an input at which both versions agree,
//! a pin of another element, a transformed or shadowed element, and a diff
//! that also changes another line the tuple reads stay non-exposed. Each
//! case was compared with a real `cargo test` run when it was written.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"hexpair\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n";

const TABLE: &str = "const TABLE: &[u8; 16] = b\"0123456789abcdef\";\n";

const OWNER: &str = "pub fn byte2hex(byte: u8) -> (u8, u8) {\n    let high = TABLE[((byte & 0xf0) >> 4) as usize];\n    let low = TABLE[(byte & 0x0f) as usize];\n\n    (high, low)\n}\n";

const CHANGED_LOW: (&str, &str) = ("(byte & 0x0f)", "(byte & 0x07)");

/// A named control: the base source and the edits the diff applies.
type Case = (&'static str, String, Vec<(&'static str, &'static str)>);

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn source(table: &str, owner: &str, assertion: &str) -> String {
    format!(
        "{table}\n{owner}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn encodes_both_nibbles() {{\n        {assertion}\n    }}\n}}\n"
    )
}

/// One hunk over the whole file; both versions have the same line count.
fn whole_file_diff(old: &str, new: &str) -> Result<String, String> {
    let (old_lines, new_lines): (Vec<&str>, Vec<&str>) =
        (old.lines().collect(), new.lines().collect());
    if old_lines.len() != new_lines.len() {
        return Err("both versions must have the same line count".to_string());
    }
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{0} +1,{0} @@\n",
        old_lines.len()
    );
    for (old_line, new_line) in old_lines.iter().zip(&new_lines) {
        if old_line == new_line {
            diff.push_str(&format!(" {old_line}\n"));
        } else {
            diff.push_str(&format!("-{old_line}\n+{new_line}\n"));
        }
    }
    Ok(diff)
}

/// The class of the finding on the changed `let low` line.
fn class_of(old: &str, edits: &[(&str, &str)]) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-tuple-element-binding-return-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let mut new = old.to_string();
    for (from, to) in edits {
        if !new.contains(from) {
            return Err(format!("fixture edit {from:?} does not apply"));
        }
        new = new.replacen(from, to, 1);
    }
    std::fs::create_dir_all(fixture.0.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(fixture.0.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(fixture.0.join("src/lib.rs"), &new).map_err(|error| error.to_string())?;
    std::fs::write(fixture.0.join("diff.patch"), whole_file_diff(old, &new)?)
        .map_err(|error| error.to_string())?;
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let finding = output
        .findings
        .into_iter()
        .find(|finding| finding.probe.expression.starts_with("let low"))
        .ok_or("missing the changed `let low` finding")?;
    Ok(finding.class)
}

#[test]
fn an_exact_tuple_pin_that_differs_at_the_changed_element_is_exposed() -> Result<(), String> {
    // Real run: `cargo test` fails, `(b'6', b'3')` vs `(b'6', b'b')`.
    let old = source(TABLE, OWNER, "assert_eq!(byte2hex(0x6b), (b'6', b'b'));");
    assert_eq!(class_of(&old, &[CHANGED_LOW])?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_input_at_which_both_versions_agree_is_not_a_discriminator() -> Result<(), String> {
    // Real run: `cargo test` passes; `0x3 & 0x07 == 0x3 & 0x0f`.
    let old = source(TABLE, OWNER, "assert_eq!(byte2hex(0x63), (b'6', b'3'));");
    assert_eq!(
        class_of(&old, &[CHANGED_LOW])?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn shapes_the_tuple_reading_does_not_decide_stay_unexposed() -> Result<(), String> {
    let pin = "assert_eq!(byte2hex(0x6b), (b'6', b'b'));";
    let cases: [Case; 5] = [
        (
            "a pin of the other element only (real run passes)",
            source(TABLE, OWNER, "assert_eq!(byte2hex(0x6b).0, b'6');"),
            vec![CHANGED_LOW],
        ),
        (
            "a transformed element",
            source(
                TABLE,
                &OWNER.replace("(high, low)", "(high, low + 1)"),
                "assert_eq!(byte2hex(0x6b), (b'6', b'c'));",
            ),
            vec![CHANGED_LOW],
        ),
        (
            "a shadowed binding",
            source(
                TABLE,
                &OWNER.replace(
                    "\n\n    (high, low)",
                    "\n    let low = low;\n    (high, low)",
                ),
                pin,
            ),
            vec![CHANGED_LOW],
        ),
        (
            "another element's line also changes",
            source(TABLE, OWNER, pin),
            vec![CHANGED_LOW, ("(byte & 0xf0)", "(byte & 0x70)")],
        ),
        (
            "the table the elements read also changes",
            source(TABLE, OWNER, pin),
            vec![CHANGED_LOW, ("abcdef\"", "abcdex\"")],
        ),
    ];
    for (name, old, edits) in cases {
        let class = class_of(&old, &edits)?;
        assert!(
            !matches!(class, ExposureClass::Exposed | ExposureClass::WeaklyExposed),
            "{name}: {class:?}"
        );
    }
    Ok(())
}

/// #18859: the same exact tuple pin, placed where it never runs, cannot
/// notice the change (real runs pass on both versions), so the tuple reading
/// does not evaluate it and the finding does not read `exposed`.
#[test]
fn a_tuple_pin_that_never_runs_is_not_a_discriminator() -> Result<(), String> {
    let pin = "assert_eq!(byte2hex(0x6b), (b'6', b'b'));";
    let cases: [(&str, String); 4] = [
        (
            "an uncalled closure",
            source(TABLE, OWNER, &format!("let _check = || {pin}")),
        ),
        (
            "a literal-false block",
            source(TABLE, OWNER, &format!("if false {{ {pin} }}")),
        ),
        (
            "after a return",
            source(TABLE, OWNER, &format!("return;\n        {pin}")),
        ),
        (
            "a should_panic test",
            source(TABLE, OWNER, &format!("{pin}\n        panic!(\"done\");")).replace(
                "#[test]\n    fn encodes_both_nibbles",
                "#[test]\n    #[should_panic]\n    fn encodes_both_nibbles",
            ),
        ),
    ];
    for (name, old) in cases {
        let class = class_of(&old, &[CHANGED_LOW])?;
        assert_ne!(class, ExposureClass::Exposed, "{name}");
    }
    Ok(())
}
