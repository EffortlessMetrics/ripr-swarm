//! End-to-end witness for RIPR-SPEC-0229 decision 5: a check helper's
//! literal arguments select a changed arm.
//!
//! A test that calls `check_color('S', "black")`, where the helper asserts
//! `suit_color(suit) == want`, lends the literal `'S'` to the owner call. The
//! literal selects the changed `'C' | 'S'` arm and the helper's exact
//! assertion pins that call's result, so the arm reads exposed. A literal
//! that selects another arm, or a variable argument, lends nothing.

use ripr::{CheckInput, CheckOutput, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = r#"pub fn suit_color(suit: char) -> &'static str {
    match suit {
        'H' | 'D' => "red",
        'C' | 'S' => "black",
        _ => "unknown",
    }
}
"#;

const DIFF: &str = r#"diff --git a/src/lib.rs b/src/lib.rs
index 0000000..1111111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,7 +1,7 @@
 pub fn suit_color(suit: char) -> &'static str {
     match suit {
         'H' | 'D' => "red",
-        'C' | 'S' => "black",
+        'S' | 'C' => "black",
         _ => "unknown",
     }
 }
"#;

const SELECTING_TEST: &str = r#"use match_arm_helper_selection::suit_color;

fn check_color(suit: char, want: &str) {
    assert_eq!(suit_color(suit), want);
}

#[test]
fn suits_have_colors() {
    check_color('H', "red");
    check_color('S', "black");
}
"#;

const OTHER_ARM_TEST: &str = r#"use match_arm_helper_selection::suit_color;

fn check_color(suit: char, want: &str) {
    assert_eq!(suit_color(suit), want);
}

#[test]
fn hearts_are_red() {
    check_color('H', "red");
}
"#;

const VARIABLE_TEST: &str = r#"use match_arm_helper_selection::suit_color;

fn check_color(suit: char, want: &str) {
    assert_eq!(suit_color(suit), want);
}

#[test]
fn spades_are_black() {
    let suit = 'S';
    check_color(suit, "black");
}
"#;

const MACRO_SHADOW_TEST: &str = r#"use match_arm_helper_selection::suit_color as _real;

macro_rules! fake {
    () => {
        fn suit_color(_s: char) -> &'static str {
            "black"
        }
    };
}
fake!();

#[test]
fn spades_are_black() {
    assert_eq!(suit_color('S'), "black");
}
"#;

const MACRO_SHADOW_HELPER_TEST: &str = r#"macro_rules! fake {
    () => {
        fn suit_color(_s: char) -> &'static str {
            "black"
        }
    };
}
fake!();

fn check_color(suit: char, want: &str) {
    assert_eq!(suit_color(suit), want);
}

#[test]
fn spades_are_black() {
    check_color('S', "black");
}
"#;

// Discriminating pair for the macro rule alone: both sources carry the real
// own-crate import (so no import-defeat gate fires) and the same check
// helper; only the name the macro defines differs.
const MACRO_ONLY_SHADOW_HELPER_TEST: &str = r#"use match_arm_helper_selection::suit_color;

macro_rules! fake {
    () => {
        fn suit_color(_s: char) -> &'static str {
            "black"
        }
    };
}
fake!();

fn check_color(suit: char, want: &str) {
    assert_eq!(suit_color(suit), want);
}

#[test]
fn spades_are_black() {
    check_color('S', "black");
}
"#;

const UNRELATED_MACRO_TEST: &str = r#"use match_arm_helper_selection::suit_color;

macro_rules! unrelated {
    () => {
        fn other_helper() -> u8 {
            1
        }
    };
}
unrelated!();

#[test]
fn spades_are_black() {
    assert_eq!(suit_color('S'), "black");
}
"#;

// #8467 finding 3: a macro whose definition is not in this file, invoked at
// statement position with an item spelled in its arguments. The item lands in
// the test body and shadows the imported owner for the call that follows.
const STATEMENT_ITEM_MACRO_TEST: &str = r#"use match_arm_helper_selection::suit_color;

#[test]
fn spades_are_black() {
    support::emit!(fn suit_color(_s: char) -> &'static str { "black" });
    assert_eq!(suit_color('S'), "black");
}
"#;

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(test_source: &str) -> Result<Self, String> {
        // A process-wide sequence, not the clock: parallel tests on Windows
        // read the same `SystemTime`, share one root, and overwrite each
        // other's fixture.
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ripr-match-arm-helper-selection-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create test directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"match-arm-helper-selection\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), SOURCE)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("tests/suits.rs"), test_source)
            .map_err(|error| format!("write test failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), DIFF)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn check(&self) -> Result<CheckOutput, String> {
        check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Every match-arm finding on the changed line. The line yields more than
/// one match-arm probe (the pattern and the whole arm); each must carry the
/// same verdict.
fn changed_arms(output: &CheckOutput) -> Result<Vec<&ripr::Finding>, String> {
    let findings = output
        .findings
        .iter()
        .filter(|finding| {
            finding.probe.family == ProbeFamily::MatchArm && finding.probe.location.line == 4
        })
        .collect::<Vec<_>>();
    if findings.is_empty() {
        let observed = output
            .findings
            .iter()
            .map(|finding| {
                format!(
                    "{}:{}:{}",
                    finding.probe.family.as_str(),
                    finding.probe.location.line,
                    finding.probe.expression
                )
            })
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(format!("missing changed match arm; observed {observed}"));
    }
    Ok(findings)
}

#[test]
fn a_helper_lent_literal_that_selects_the_arm_exposes_it() -> Result<(), String> {
    let repo = TempRepo::create(SELECTING_TEST)?;
    let output = repo.check()?;
    for finding in changed_arms(&output)? {
        assert_eq!(
            finding.class,
            ripr::ExposureClass::Exposed,
            "`check_color('S', \"black\")` selects and pins the changed arm: {:?}",
            finding.ripr.reveal.discriminate
        );
    }
    Ok(())
}

#[test]
fn a_helper_lent_literal_for_another_arm_does_not_expose_it() -> Result<(), String> {
    let repo = TempRepo::create(OTHER_ARM_TEST)?;
    let output = repo.check()?;
    for finding in changed_arms(&output)? {
        assert_ne!(
            finding.class,
            ripr::ExposureClass::Exposed,
            "`'H'` selects the red arm, not the changed one: {:?}",
            finding.ripr.reveal.discriminate
        );
        // Decision 5 credits only: a helper call never names the arm as
        // unselected, even when its lent literal selects another arm.
        assert!(
            !finding
                .ripr
                .infect
                .summary
                .contains("No related test call selects arm"),
            "a helper-lent literal must not name the arm as unselected: {:?}",
            finding.ripr.infect
        );
    }
    Ok(())
}

#[test]
fn a_variable_helper_argument_does_not_expose_the_arm() -> Result<(), String> {
    let repo = TempRepo::create(VARIABLE_TEST)?;
    let output = repo.check()?;
    for finding in changed_arms(&output)? {
        assert_ne!(
            finding.class,
            ripr::ExposureClass::Exposed,
            "a variable argument is not a lent literal: {:?}",
            finding.ripr.reveal.discriminate
        );
    }
    Ok(())
}

#[test]
fn a_macro_defined_same_named_fn_does_not_expose_the_arm() -> Result<(), String> {
    for source in [MACRO_SHADOW_TEST, MACRO_SHADOW_HELPER_TEST] {
        let repo = TempRepo::create(source)?;
        let output = repo.check()?;
        for finding in changed_arms(&output)? {
            assert_ne!(
                finding.class,
                ripr::ExposureClass::Exposed,
                "a test-file macro defines its own `suit_color`; the call never reaches the owner: {:?}",
                finding.ripr.reveal.discriminate
            );
        }
    }
    Ok(())
}

#[test]
fn the_macro_alone_defeats_the_helper_credit() -> Result<(), String> {
    // Control: the same source with the macro defining another name credits.
    let control = MACRO_ONLY_SHADOW_HELPER_TEST.replace("fn suit_color", "fn other_name");
    assert_ne!(
        control, MACRO_ONLY_SHADOW_HELPER_TEST,
        "control must differ"
    );
    let repo = TempRepo::create(&control)?;
    let control_output = repo.check()?;
    let arms = changed_arms(&control_output)?;
    assert!(!arms.is_empty(), "the changed arm must be analyzed");
    for finding in arms {
        assert_eq!(
            finding.class,
            ripr::ExposureClass::Exposed,
            "control: the real import reaches the owner: {:?}",
            finding.ripr.reveal.discriminate
        );
    }
    let repo = TempRepo::create(MACRO_ONLY_SHADOW_HELPER_TEST)?;
    for finding in changed_arms(&repo.check()?)? {
        assert_ne!(
            finding.class,
            ripr::ExposureClass::Exposed,
            "the macro-defined `suit_color` must defeat the credit: {:?}",
            finding.ripr.reveal.discriminate
        );
    }
    Ok(())
}

#[test]
fn a_macro_defining_an_unrelated_fn_still_exposes_the_arm() -> Result<(), String> {
    let repo = TempRepo::create(UNRELATED_MACRO_TEST)?;
    let output = repo.check()?;
    for finding in changed_arms(&output)? {
        assert_eq!(
            finding.class,
            ripr::ExposureClass::Exposed,
            "a macro that defines `other_helper` cannot shadow `suit_color`: {:?}",
            finding.ripr.reveal.discriminate
        );
    }
    Ok(())
}

#[test]
fn a_statement_macro_spelling_a_same_named_fn_does_not_expose_the_arm() -> Result<(), String> {
    // Controls: the same statement macro spelling another item's name, a
    // longer name, or calling the owner declares no `suit_color`.
    let spelled = "support::emit!(fn suit_color(_s: char) -> &'static str { \"black\" });";
    for replacement in [
        "support::emit!(fn other_name(_s: char) -> &'static str { \"black\" });",
        "support::emit!(fn suit_color_total(_s: char) -> &'static str { \"black\" });",
        "support::emit!(suit_color('H'));",
    ] {
        let control = STATEMENT_ITEM_MACRO_TEST.replace(spelled, replacement);
        assert_ne!(control, STATEMENT_ITEM_MACRO_TEST, "control must differ");
        let repo = TempRepo::create(&control)?;
        let control_output = repo.check()?;
        let arms = changed_arms(&control_output)?;
        assert!(!arms.is_empty(), "the changed arm must be analyzed");
        for finding in arms {
            assert_eq!(
                finding.class,
                ripr::ExposureClass::Exposed,
                "control `{replacement}`: the import reaches the owner: {:?}",
                finding.ripr.reveal.discriminate
            );
        }
    }
    for shadow in [
        spelled,
        "emit!(fn suit_color(_s: char) -> &'static str { \"black\" });",
        "emit! { fn suit_color(_s: char) -> &'static str { \"black\" } }",
        "emit!(const fn suit_color(_s: char) -> &'static str { \"black\" });",
    ] {
        let source = STATEMENT_ITEM_MACRO_TEST.replace(spelled, shadow);
        assert!(source.contains(shadow), "the shadow must be present");
        let repo = TempRepo::create(&source)?;
        let output = repo.check()?;
        let arms = changed_arms(&output)?;
        assert!(!arms.is_empty(), "the changed arm must be analyzed");
        for finding in arms {
            assert_ne!(
                finding.class,
                ripr::ExposureClass::Exposed,
                "`{shadow}` may put its own `suit_color` in the body; the call may not reach the owner: {:?}",
                finding.ripr.reveal.discriminate
            );
        }
    }
    Ok(())
}

#[test]
fn a_std_expression_macro_spelling_a_same_named_fn_still_exposes_the_arm() -> Result<(), String> {
    // #8467 finding 7: `stringify!` expands to a string literal, so the item
    // it spells is never defined. The same tokens handed to a macro whose
    // expansion is unread withhold the credit (the test above).
    let spelled = "support::emit!(fn suit_color(_s: char) -> &'static str { \"black\" });";
    for replacement in [
        "stringify!(fn suit_color(_s: char) -> &'static str { \"black\" });",
        "std::stringify!(fn suit_color(_s: char) -> &'static str { \"black\" });",
    ] {
        let source = STATEMENT_ITEM_MACRO_TEST.replace(spelled, replacement);
        assert_ne!(source, STATEMENT_ITEM_MACRO_TEST, "source must differ");
        let repo = TempRepo::create(&source)?;
        let output = repo.check()?;
        let arms = changed_arms(&output)?;
        assert!(!arms.is_empty(), "the changed arm must be analyzed");
        // The macro defines no item, so no shadow refuses the arm; the #12010
        // identity gate still finds no sink identity for the import-reached
        // call, so the arm reads weak rather than refused (#17712).
        for finding in arms {
            assert_eq!(
                finding.class,
                ripr::ExposureClass::WeaklyExposed,
                "`{replacement}` defines no item; the import reaches the owner: {:?}",
                finding.ripr.reveal.discriminate
            );
            assert!(
                finding
                    .ripr
                    .reveal
                    .discriminate
                    .summary
                    .contains("(identity_unresolved)"),
                "{:?}",
                finding.ripr.reveal.discriminate
            );
        }
    }
    Ok(())
}
