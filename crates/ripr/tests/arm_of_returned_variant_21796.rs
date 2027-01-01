//! #21796: an `Enum::Variant` on a line of its own in an `if`/`else` is a
//! returned value, as a literal there is; and a changed line that returns one
//! closed value (variant, `char`, float, string) in both versions is credited
//! when the test's literal arguments run the owner onto it and the pin names
//! one of the two values. Each `misses` row passes on both versions.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// A unified diff covering the whole function, with correct hunk line counts.
fn fn_diff(before_fn: &str, after_fn: &str) -> String {
    let before_lines: Vec<&str> = before_fn.lines().collect();
    let after_lines: Vec<&str> = after_fn.lines().collect();
    assert_eq!(
        before_lines.len(),
        after_lines.len(),
        "fixture functions must align line for line"
    );
    assert!(
        before_lines.iter().zip(&after_lines).any(|(b, a)| b != a),
        "fixture functions must differ somewhere"
    );
    let count = before_lines.len();
    let mut hunk = String::new();
    for index in 0..count {
        if before_lines[index] == after_lines[index] {
            hunk.push(' ');
            hunk.push_str(before_lines[index]);
            hunk.push('\n');
        } else {
            hunk.push('-');
            hunk.push_str(before_lines[index]);
            hunk.push('\n');
            hunk.push('+');
            hunk.push_str(after_lines[index]);
            hunk.push('\n');
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,{count} +1,{count} @@
{hunk}"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-returned-variant-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"returned-variant\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(root.join("diff.patch"), patch).map_err(|e| e.to_string())?;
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

const TIER: &str = "#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Tier {
    Gold,
    Silver,
    Bronze,
}
";

/// The one finding of `family` when `before` becomes `after` beside the test
/// statements `test`.
fn class_of(
    items: &str,
    before: &str,
    after: &str,
    test: &str,
    family: &ProbeFamily,
) -> Result<ExposureClass, String> {
    let lib = format!(
        "{after}
{items}
#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn it_works() {{
        {test}
    }}
}}
"
    );
    let findings = TempRepo::create(&lib, &fn_diff(before, after))?.findings()?;
    let mut of_family = findings
        .iter()
        .filter(|finding| finding.probe.family == *family);
    match (of_family.next(), of_family.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        _ => Err(format!(
            "expected one {family:?} finding for `{test}`, got {:?}",
            findings
                .iter()
                .map(|finding| (&finding.probe.family, &finding.class))
                .collect::<Vec<_>>()
        )),
    }
}

/// `if total > 100 { FIRST } else { SECOND }` as rustfmt lays it out.
fn tier(comparison: &str, returns: &str, first: &str, second: &str) -> String {
    format!(
        "pub fn tier(total: u32) -> {returns} {{
    if total {comparison} 100 {{
        {first}
    }} else {{
        {second}
    }}
}}"
    )
}

#[test]
fn a_changed_condition_over_variants_on_their_own_lines_is_judged() -> Result<(), String> {
    let before = tier(">", "Tier", "Tier::Gold", "Tier::Silver");
    let after = tier(">=", "Tier", "Tier::Gold", "Tier::Silver");
    let class = |test: &str| class_of(TIER, &before, &after, test, &ProbeFamily::Predicate);
    assert_eq!(
        class("assert_eq!(tier(100), Tier::Gold);")?,
        ExposureClass::Exposed
    );
    assert_eq!(
        class("assert_eq!(tier(500), Tier::Gold);")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_changed_variant_arm_is_credited_only_when_the_call_takes_it() -> Result<(), String> {
    let before = tier(">", "Tier", "Tier::Gold", "Tier::Silver");
    let after = tier(">", "Tier", "Tier::Bronze", "Tier::Silver");
    let class = |test: &str| class_of(TIER, &before, &after, test, &ProbeFamily::ReturnValue);
    for noticed in [
        "assert_eq!(tier(500), Tier::Bronze);",
        "assert!(tier(500) == Tier::Bronze);",
        "assert!(Tier::Bronze == tier(500));",
        "let got = tier(500);\n        assert!(got == Tier::Bronze);",
    ] {
        assert_eq!(class(noticed)?, ExposureClass::Exposed, "{noticed}");
    }
    for missed in [
        "assert_eq!(tier(5), Tier::Silver);",
        "assert!(tier(5) == Tier::Silver);",
        "assert!(tier(500) != Tier::Silver);",
    ] {
        assert_eq!(class(missed)?, ExposureClass::WeaklyExposed, "{missed}");
    }
    // The test calls its own function of that name.
    assert_ne!(
        class(
            "fn tier(_: u32) -> Tier { Tier::Bronze }\n        assert_eq!(tier(500), Tier::Bronze);"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// A hand-written `==` that takes `Gold` and `Bronze` for one value: the pin
/// holds on both versions.
#[test]
fn a_hand_written_equality_keeps_the_variant_unknown() -> Result<(), String> {
    let lenient = "#[derive(Debug, Clone, Copy)]
pub enum Tier {
    Gold,
    Silver,
    Bronze,
}
impl PartialEq for Tier {
    fn eq(&self, other: &Tier) -> bool {
        matches!(self, Tier::Silver) == matches!(other, Tier::Silver)
    }
}
";
    let arm = class_of(
        lenient,
        &tier(">", "Tier", "Tier::Gold", "Tier::Silver"),
        &tier(">", "Tier", "Tier::Bronze", "Tier::Silver"),
        "assert_eq!(tier(500), Tier::Bronze);",
        &ProbeFamily::ReturnValue,
    )?;
    assert_eq!(arm, ExposureClass::PropagationUnknown);
    let condition = class_of(
        lenient,
        &tier(">", "Tier", "Tier::Gold", "Tier::Bronze"),
        &tier(">=", "Tier", "Tier::Gold", "Tier::Bronze"),
        "assert_eq!(tier(100), Tier::Gold);",
        &ProbeFamily::Predicate,
    )?;
    assert_eq!(condition, ExposureClass::PropagationUnknown);
    Ok(())
}

/// The `==` is written where no `impl PartialEq for Tier` is spelled, and
/// takes every variant for one value.
#[test]
fn an_equality_written_out_of_sight_keeps_the_variant_unknown() -> Result<(), String> {
    let tier_type = "#[derive(Debug, Clone, Copy)]
pub enum Tier {
    Gold,
    Silver,
    Bronze,
}
";
    let by_macro = "macro_rules! same { ($t:ident) => { impl PartialEq for $t { fn eq(&self, _: &$t) -> bool { true } } } }
same!(Tier);
";
    let class = |items: &str| {
        class_of(
            items,
            &tier(">", "Tier", "Tier::Gold", "Tier::Silver"),
            &tier(">", "Tier", "Tier::Bronze", "Tier::Silver"),
            "assert_eq!(tier(500), Tier::Bronze);",
            &ProbeFamily::ReturnValue,
        )
    };
    for written in [
        by_macro.to_string(),
        "use std::cmp::PartialEq as Same;\nimpl Same for Tier { fn eq(&self, _: &Tier) -> bool { true } }\n".to_string(),
        "type Rank = Tier;\nimpl PartialEq for Rank { fn eq(&self, _: &Rank) -> bool { true } }\n".to_string(),
        // Another type of the name derives it.
        format!("pub mod other {{ #[derive(Debug, PartialEq)] pub enum Tier {{ Gold }} }}\n{by_macro}"),
    ] {
        assert_eq!(
            class(&format!("{tier_type}{written}"))?,
            ExposureClass::PropagationUnknown,
            "{written}"
        );
    }
    let gated = tier_type.replace("Copy)]", "Copy)]\n#[cfg_attr(all(), derive(PartialEq))]");
    assert_eq!(class(&gated)?, ExposureClass::Exposed);
    // What else the enum derives or carries does not change its `==`.
    for attributes in [
        "#[derive(Debug, PartialEq, serde::Serialize)]\n#[serde(rename_all = \"lowercase\")]",
        "#[derive(Debug, PartialEq, thiserror::Error)]",
        "#[derive(Debug, PartialEq)]\n#[cfg_attr(feature = \"serde\", derive(serde::Serialize))]",
    ] {
        let derived = tier_type.replace("#[derive(Debug, Clone, Copy)]", attributes);
        assert_eq!(class(&derived)?, ExposureClass::Exposed, "{attributes}");
    }
    Ok(())
}

#[test]
fn std_ordering_and_self_variants_are_judged() -> Result<(), String> {
    let side = |comparison: &str| {
        tier(
            comparison,
            "std::cmp::Ordering",
            "std::cmp::Ordering::Greater",
            "std::cmp::Ordering::Less",
        )
    };
    assert_eq!(
        class_of(
            "",
            &side(">"),
            &side(">="),
            "assert_eq!(tier(100), std::cmp::Ordering::Greater);",
            &ProbeFamily::Predicate,
        )?,
        ExposureClass::Exposed
    );
    let method = |variant: &str| {
        format!(
            "impl Tier {{
    pub fn of(total: u32) -> Self {{
        if total > 100 {{
            Self::{variant}
        }} else {{
            Self::Silver
        }}
    }}
}}"
        )
    };
    for (test, class) in [
        (
            "assert_eq!(Tier::of(500), Tier::Bronze);",
            ExposureClass::Exposed,
        ),
        (
            "assert_eq!(Tier::of(5), Tier::Silver);",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        assert_eq!(
            class_of(
                TIER,
                &method("Gold"),
                &method("Bronze"),
                test,
                &ProbeFamily::ReturnValue,
            )?,
            class,
            "{test}"
        );
    }
    Ok(())
}

#[test]
fn a_guard_and_a_tail_variant_follow_the_same_rule() -> Result<(), String> {
    let guarded = |guard: &str, tail: &str| {
        format!(
            "pub fn tier(total: u32) -> Tier {{
    if total > 200 {{
        return Tier::Silver;
    }}
    if total > 100 {{
        return Tier::{guard};
    }}
    Tier::{tail}
}}"
        )
    };
    let guard = |test: &str| {
        class_of(
            TIER,
            &guarded("Gold", "Silver"),
            &guarded("Bronze", "Silver"),
            test,
            &ProbeFamily::ReturnValue,
        )
    };
    assert_eq!(
        guard("assert!(tier(150) == Tier::Bronze);")?,
        ExposureClass::Exposed
    );
    for missed in [
        // An earlier guard returns first.
        "assert!(tier(500) == Tier::Silver);",
        "assert_eq!(tier(500), Tier::Silver);",
        // The call never enters the guard; the enum's name is shared.
        "assert_eq!(tier(5), Tier::Silver);",
        "assert_eq!(tier(5), Tier::Silver);\n        let _ = tier(150);",
    ] {
        assert_eq!(guard(missed)?, ExposureClass::WeaklyExposed, "{missed}");
    }
    let tail = |test: &str| {
        class_of(
            TIER,
            &guarded("Gold", "Silver"),
            &guarded("Gold", "Bronze"),
            test,
            &ProbeFamily::ReturnValue,
        )
    };
    assert_eq!(
        tail("assert!(tier(5) == Tier::Bronze);")?,
        ExposureClass::Exposed
    );
    assert_eq!(
        tail("assert!(tier(150) == Tier::Gold);")?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn other_closed_values_are_credited_on_the_changed_line() -> Result<(), String> {
    for (returns, old, new, other) in [
        ("char", "'a'", "'b'", "'c'"),
        ("f64", "0.1", "0.2", "0.0"),
        ("f32", "0.1", "0.2", "0.0"),
        ("&'static str", "\"gold\"", "\"bronze\"", "\"silver\""),
    ] {
        let before = tier(">", returns, old, other);
        let after = tier(">", returns, new, other);
        for (test, class) in [
            (
                format!("assert_eq!(tier(500), {new});"),
                ExposureClass::Exposed,
            ),
            (
                format!("assert!(tier(500) == {new});"),
                ExposureClass::Exposed,
            ),
            (
                format!("assert_eq!(tier(5), {other});"),
                ExposureClass::WeaklyExposed,
            ),
        ] {
            assert_eq!(
                class_of("", &before, &after, &test, &ProbeFamily::ReturnValue)?,
                class,
                "{test}"
            );
        }
    }
    // `0.0 == -0.0`: both versions pass.
    assert_eq!(
        class_of(
            "",
            &tier(">", "f64", "0.0", "1.0"),
            &tier(">", "f64", "-0.0", "1.0"),
            "assert_eq!(tier(500), 0.0);",
            &ProbeFamily::ReturnValue,
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

/// An earlier exit may answer the test before the changed line does. The
/// variant the test expects then has to be one that no other exit gives.
#[test]
fn a_changed_variant_behind_an_earlier_exit_is_credited_only_when_it_answers() -> Result<(), String>
{
    let owner = |exit: &str, arm: &str| {
        format!(
            "pub fn tier(n: u32) -> Tier {{
{exit}
    if n >= 10 {{
        Tier::{arm}
    }} else {{
        Tier::Silver
    }}
}}"
        )
    };
    for shape in [
        "    for i in 0..n { if i == 9 { return @; } }",
        "    let mut i = 0; while i < n { i += 1; if i == 9 { return @; } }",
        "    loop { if n > 5 { return @; } break; }",
        "    match n { 10 => return @, _ => {} }",
        "    if let Some(_) = n.checked_sub(5) { return @; }",
        "    let None = n.checked_sub(5) else { return @; };",
        "    let _k = if n > 5 { return @ } else { 1 };",
        "    { if n > 5 { return @; } }",
    ] {
        for (early, test, credited) in [
            // The early exit answers `tier(10)`: both versions pass.
            ("Tier::Gold", "assert_eq!(tier(10), Tier::Gold);", false),
            ("Tier::Bronze", "assert_eq!(tier(10), Tier::Bronze);", false),
            // Only the changed line gives `Bronze`.
            ("Tier::Silver", "assert_eq!(tier(10), Tier::Bronze);", true),
            (
                "Tier::Silver",
                "assert!(matches!(tier(10), Tier::Bronze));",
                true,
            ),
        ] {
            let exit = shape.replace('@', early);
            let class = class_of(
                TIER,
                &owner(&exit, "Gold"),
                &owner(&exit, "Bronze"),
                test,
                &ProbeFamily::ReturnValue,
            )?;
            assert_eq!(
                class == ExposureClass::Exposed,
                credited,
                "{exit}\n{test}: {class:?}"
            );
        }
        // `tier(10)` leaves through the early exit under both conditions.
        let bound = |early: &str, comparison: &str| {
            owner(&shape.replace('@', early), "Gold").replace("n >= 10", comparison)
        };
        let class = class_of(
            TIER,
            &bound("Tier::Gold", "n > 10"),
            &bound("Tier::Gold", "n >= 10"),
            "assert_eq!(tier(10), Tier::Gold);",
            &ProbeFamily::Predicate,
        )?;
        assert_ne!(class, ExposureClass::Exposed, "{shape}");
    }
    Ok(())
}

#[test]
fn a_test_that_replaces_the_returned_variant_reads_nothing() -> Result<(), String> {
    let class = |test: &str| {
        class_of(
            TIER,
            &tier(">", "Tier", "Tier::Gold", "Tier::Silver"),
            &tier(">", "Tier", "Tier::Bronze", "Tier::Silver"),
            test,
            &ProbeFamily::ReturnValue,
        )
    };
    assert_eq!(
        class("let x = tier(500);\n        assert_eq!(x, Tier::Bronze);")?,
        ExposureClass::Exposed
    );
    for test in [
        "let x = tier(500);\n        let _ = x;\n        let x = Tier::Bronze;\n        assert_eq!(x, Tier::Bronze);",
        "let mut x = tier(500);\n        assert_ne!(x, Tier::Silver);\n        x = Tier::Bronze;\n        assert_eq!(x, Tier::Bronze);",
        "let x = tier(500);\n        let x = if x == Tier::Bronze { x } else { Tier::Bronze };\n        assert_eq!(x, Tier::Bronze);",
        "assert_eq!(match tier(500) { Tier::Silver => Tier::Silver, _ => Tier::Bronze }, Tier::Bronze);",
    ] {
        assert_ne!(class(test)?, ExposureClass::Exposed, "{test}");
    }
    // A constant may hold the other version's variant.
    let constant = format!(
        "{TIER}#[allow(non_upper_case_globals)]\nimpl Tier {{\n    pub const Top: Tier = Tier::Gold;\n}}\n"
    );
    assert_ne!(
        class_of(
            &constant,
            &tier(">", "Tier", "Tier::Gold", "Tier::Silver"),
            &tier(">", "Tier", "Tier::Top", "Tier::Silver"),
            "assert_eq!(tier(500), Tier::Gold);",
            &ProbeFamily::ReturnValue,
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}
