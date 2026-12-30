//! Public-path controls: the closed readers behind the bare-call scalar pin,
//! the tuple-struct operand gate and the guard-return pin must not pair the
//! old changed line with the new owner's other lines.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// One owner body line: `' '` context, `'-'` removed, `'+'` added.
type Row = (char, &'static str);

struct Shape {
    prelude: &'static str,
    signature: &'static str,
    old_signature: Option<&'static str>,
    /// A line the diff removes directly above the unchanged signature (a doc
    /// comment); the diff places it at the owner's first line.
    removed_above: Option<&'static str>,
    rows: Vec<Row>,
    assertion: &'static str,
}

impl Shape {
    fn lib(&self) -> String {
        let mut text = String::from(self.prelude);
        text.push_str(self.signature);
        text.push('\n');
        for (kind, line) in &self.rows {
            if *kind != '-' {
                text.push_str(&format!("    {line}\n"));
            }
        }
        text.push_str(&format!(
            "}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn pins() {{\n        {}\n    }}\n}}\n",
            self.assertion
        ));
        text
    }

    fn start(&self) -> usize {
        self.prelude.lines().count() + 1
    }

    fn patch(&self) -> String {
        let mut entries: Vec<Row> = match self.old_signature {
            Some(old) => vec![('-', old), ('+', self.signature)],
            None => vec![(' ', self.signature)],
        };
        if let Some(above) = self.removed_above {
            entries.insert(0, ('-', above));
        }
        entries.extend(self.rows.iter().copied());
        entries.push((' ', "}"));
        let old = entries.iter().filter(|(kind, _)| *kind != '+').count();
        let new = entries.iter().filter(|(kind, _)| *kind != '-').count();
        let mut text = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{s},{old} +{s},{new} @@\n",
            s = self.start()
        );
        // Git groups a changed block as its removals, then its additions.
        let mut removed = String::new();
        let mut added = String::new();
        for (kind, line) in entries {
            // Owner body lines are indented; the signature and closing brace
            // are not.
            let indent = if line == self.signature
                || Some(line) == self.old_signature
                || Some(line) == self.removed_above
                || line == "}"
            {
                ""
            } else {
                "    "
            };
            match kind {
                '-' => removed.push_str(&format!("-{indent}{line}\n")),
                '+' => added.push_str(&format!("+{indent}{line}\n")),
                _ => {
                    text.push_str(&removed);
                    text.push_str(&added);
                    removed.clear();
                    added.clear();
                    text.push_str(&format!(" {indent}{line}\n"));
                }
            }
        }
        text.push_str(&removed);
        text.push_str(&added);
        text
    }

    /// The new-side line number of the row at `index` among kept rows.
    fn line_of(&self, text: &str) -> Option<usize> {
        let mut at = self.start() + 1;
        for (kind, line) in &self.rows {
            if *kind == '-' {
                continue;
            }
            if *line == text {
                return Some(at);
            }
            at += 1;
        }
        None
    }
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(shape: &Shape) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-closed-siblings-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"siblings\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), shape.lib()).map_err(|error| error.to_string())?;
        std::fs::write(root.join("diff.patch"), shape.patch())
            .map_err(|error| error.to_string())?;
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
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Class of the single finding on the new result line holding `result`.
fn class(shape: &Shape, result: &str) -> Result<ExposureClass, String> {
    let repo = TempRepo::create(shape)?;
    let line = shape
        .line_of(result)
        .ok_or_else(|| format!("premise: result line {result:?} in the new owner"))?;
    let findings = repo.findings()?;
    let mut on_line = findings.iter().filter(|finding| {
        finding.probe.location.line == line
            && finding.probe.expression.trim() == result.trim_end_matches(';')
    });
    match (on_line.next(), on_line.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        _ => Err(format!(
            "premise: one finding on line {line} for {result:?}; all: {:?}",
            findings
                .iter()
                .map(|f| (
                    f.probe.location.line,
                    f.probe.expression.clone(),
                    f.class.clone()
                ))
                .collect::<Vec<_>>()
        )),
    }
}

const RESULT_SIGNATURE: &str = "pub fn owner(a: u32) -> Result<u32, u32> {";
const NEW_TAIL: &str = "Ok(a - 1)";

/// A `Result` owner, called as `owner(9)`, whose guard condition and `Ok`
/// tail change together. The diff leaves `guard` and `tail` as given.
fn result_owner(rows: Vec<Row>, pinned: &'static str) -> Shape {
    Shape {
        prelude: "",
        signature: RESULT_SIGNATURE,
        old_signature: None,
        removed_above: None,
        rows,
        assertion: pinned,
    }
}

const GUARD_5: Row = ('-', "if a > 5 { return Err(1); }");
const GUARD_20: Row = ('+', "if a > 20 { return Err(1); }");
const OLD_TAIL: Row = ('-', "Ok(a + 1)");
const NEW: Row = ('+', NEW_TAIL);

/// `a > 5` to `a > 20` and `Ok(a + 1)` to `Ok(a - 1)`: at `owner(9)` the old
/// owner takes the guard (`Err(1)`) and the new owner returns `Ok(8)`. The
/// old tail run through the new guard would be `Ok(10)`, which neither real
/// version returns.
fn guard_and_tail(pinned: &'static str) -> Shape {
    result_owner(vec![GUARD_5, GUARD_20, OLD_TAIL, NEW], pinned)
}

/// The guard's change reversed: the old owner returns `Ok(10)` at `owner(9)`
/// and the new owner takes the guard. The old tail through the new guard
/// would be `Err(1)`.
fn tail_and_guard(pinned: &'static str) -> Shape {
    result_owner(
        vec![
            ('-', "if a > 20 { return Err(1); }"),
            ('+', "if a > 5 { return Err(1); }"),
            OLD_TAIL,
            NEW,
        ],
        pinned,
    )
}

/// Only the tail changes; the guard is an unchanged context line.
fn tail_only(pinned: &'static str) -> Shape {
    result_owner(
        vec![(' ', "if a > 20 { return Err(1); }"), OLD_TAIL, NEW],
        pinned,
    )
}

/// `guard_and_tail` plus an unrelated added guard: the diff no longer shows
/// the whole old owner, and its positional pairing hands the tail line the
/// guard's old text.
fn guard_and_tail_with_added_guard(pinned: &'static str) -> Shape {
    result_owner(
        vec![
            ('+', "if a > 100 { return Err(2); }"),
            GUARD_5,
            GUARD_20,
            OLD_TAIL,
            NEW,
        ],
        pinned,
    )
}

/// Real values at `owner(9)`: old `Err(1)`, new `Ok(8)`. A pin of `Ok(10)`
/// fails on both versions, and only the old tail read through the new guard
/// returns it.
#[test]
fn a_pin_neither_real_version_returns_is_not_exposed_when_the_guard_also_changed()
-> Result<(), String> {
    assert_eq!(
        class(&guard_and_tail("assert_eq!(owner(9), Ok(10));"), NEW_TAIL)?,
        ExposureClass::WeaklyExposed
    );
    // The new value is pinned: it passes after and fails before.
    assert_eq!(
        class(&guard_and_tail("assert_eq!(owner(9), Ok(8));"), NEW_TAIL)?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// Real values at `owner(9)`: old `Ok(10)`, new `Err(1)`. A pin of `Ok(10)`
/// passes before and fails after, but the new owner leaves through the new
/// guard before the tail runs (#20277): the pin sees the guard's change, and
/// undoing the tail alone still fails it. So the tail reads `weakly_exposed`,
/// like `discount(-1, 1)` in #20277, and no longer `exposed` (#21320).
#[test]
fn a_pin_of_the_old_value_is_not_tail_credit_when_the_new_guard_takes_the_call()
-> Result<(), String> {
    assert_eq!(
        class(&tail_and_guard("assert_eq!(owner(9), Ok(10));"), NEW_TAIL)?,
        ExposureClass::WeaklyExposed
    );
    // `Ok(8)` is returned by neither version.
    assert_eq!(
        class(&tail_and_guard("assert_eq!(owner(9), Ok(8));"), NEW_TAIL)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

/// With an unrelated line added, the diff shows no exact old owner. The new
/// owner still answers: a pin of the value it returns holds now and keeps its
/// credit, and a pin of a value it provably does not return is refused.
#[test]
fn an_owner_the_diff_does_not_show_whole_credits_only_the_new_value() -> Result<(), String> {
    for (pinned, expected) in [
        (
            "assert_eq!(owner(9), Ok(10));",
            ExposureClass::WeaklyExposed,
        ),
        ("assert_eq!(owner(9), Ok(8));", ExposureClass::Exposed),
    ] {
        assert_eq!(
            class(&guard_and_tail_with_added_guard(pinned), NEW_TAIL)?,
            expected,
            "{pinned}"
        );
    }
    Ok(())
}

/// The single-changed-line path keeps its reading: either real value is
/// exposed and a value neither returns is not.
#[test]
fn a_single_changed_line_keeps_its_reading() -> Result<(), String> {
    for (pinned, expected) in [
        ("assert_eq!(owner(9), Ok(10));", ExposureClass::Exposed),
        ("assert_eq!(owner(9), Ok(8));", ExposureClass::Exposed),
        ("assert_eq!(owner(9), Ok(3));", ExposureClass::WeaklyExposed),
    ] {
        assert_eq!(class(&tail_only(pinned), NEW_TAIL)?, expected, "{pinned}");
    }
    Ok(())
}

/// The guard-return pin already refuses an owner with a second changed line
/// (`with_closed_guard_old_owner`): a scalar tail beside a changed guard
/// credits no pin, including the old tail read through the new guard.
#[test]
fn a_scalar_guard_return_pin_is_not_exposed_when_the_guard_also_changed() -> Result<(), String> {
    let scalar = |pinned| Shape {
        prelude: "",
        signature: "pub fn owner(a: u32) -> u32 {",
        old_signature: None,
        removed_above: None,
        rows: vec![
            ('-', "if a > 5 { return 7; }"),
            ('+', "if a > 20 { return 7; }"),
            ('-', "a + 1"),
            ('+', "a - 2"),
        ],
        assertion: pinned,
    };
    // Real values at `owner(9)`: 7 before and 7 after. The old tail through
    // the new guard is 10.
    assert_eq!(
        class(&scalar("assert_eq!(owner(9), 10);"), "a - 2")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

/// A doc comment deleted above the unchanged signature is placed at the
/// owner's first line but was never an owner line: the old owner is still
/// shown whole, so each pin reads as it does without the doc line.
#[test]
fn a_doc_line_removed_above_the_owner_keeps_the_old_owner_shown() -> Result<(), String> {
    let with_doc = |mut shape: Shape| {
        shape.removed_above = Some("/// Doc.");
        shape
    };
    // #21320: the new guard takes `owner(9)` before the tail, as without the
    // doc line.
    assert_eq!(
        class(
            &with_doc(tail_and_guard("assert_eq!(owner(9), Ok(10));")),
            NEW_TAIL
        )?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class(
            &with_doc(guard_and_tail("assert_eq!(owner(9), Ok(10));")),
            NEW_TAIL
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}
