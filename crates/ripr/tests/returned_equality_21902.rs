//! #21902: an owner that returns a type with a hand-written `PartialEq` is
//! compared by that `eq`. When it may take the old and the new value for one,
//! an `==` assertion confirms nothing; an assertion that reads the value
//! another way, and an `eq` that reads as telling the two apart, keep their
//! credit. Each `misses` row passes on both versions.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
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
            "ripr-returned-equality-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"returned-equality\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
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

/// `Tier` with `eq` as its hand-written equality.
fn tier_with(eq: &str) -> String {
    format!(
        "#[derive(Debug, Clone, Copy)]
pub enum Tier {{
    Gold,
    Silver,
    Bronze,
}}
impl PartialEq for Tier {{
    fn eq(&self, other: &Self) -> bool {{
        {eq}
    }}
}}
"
    )
}

/// Takes `Gold` and `Bronze` for one value, not `Silver`.
const SILVER_OR_NOT: &str = "matches!(self, Tier::Silver) == matches!(other, Tier::Silver)";

/// Every finding of the change with its discriminator summary.
fn findings(
    items: &str,
    before: &str,
    after: &str,
    test: &str,
) -> Result<Vec<(ExposureClass, String)>, String> {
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
    let findings: Vec<Finding> = TempRepo::create(&lib, &fn_diff(before, after))?.findings()?;
    if findings.is_empty() {
        return Err(format!("no finding for `{test}`"));
    }
    Ok(findings
        .into_iter()
        .map(|finding| {
            (
                finding.class,
                finding.ripr.reveal.discriminate.summary.clone(),
            )
        })
        .collect())
}

fn is_exposed(items: &str, before: &str, after: &str, test: &str) -> Result<bool, String> {
    Ok(findings(items, before, after, test)?
        .iter()
        .any(|(class, _)| *class == ExposureClass::Exposed))
}

/// `match total { 1 => ARM, _ => Tier::Silver }`.
fn arm(value: &str) -> String {
    format!(
        "pub fn tier(total: u32) -> Tier {{
    match total {{
        1 => {value},
        _ => Tier::Silver,
    }}
}}"
    )
}

fn condition(comparison: &str) -> String {
    format!(
        "pub fn tier(total: u32) -> Tier {{
    if total {comparison} 100 {{ Tier::Gold }} else {{ Tier::Bronze }}
}}"
    )
}

#[test]
fn an_equality_that_merges_the_two_values_withholds_the_pin() -> Result<(), String> {
    for eq in [
        SILVER_OR_NOT,
        "true",
        // Not read.
        "self.rank() == other.rank()",
    ] {
        let mut items = tier_with(eq);
        items.push_str("impl Tier {\n    fn rank(&self) -> u32 {\n        1\n    }\n}\n");
        for (before, after, misses) in [
            (
                arm("Tier::Gold"),
                arm("Tier::Bronze"),
                "assert_eq!(tier(1), Tier::Bronze);",
            ),
            (
                condition(">"),
                condition(">="),
                "assert_eq!(tier(100), Tier::Gold);",
            ),
        ] {
            let read = findings(&items, &before, &after, misses)?;
            assert!(
                read.iter()
                    .all(|(class, _)| *class == ExposureClass::WeaklyExposed),
                "{eq} / {misses}: {read:?}"
            );
            assert!(
                read.iter()
                    .any(|(_, summary)| summary.contains("hand-written `PartialEq`")),
                "{eq} / {misses}: {read:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_equality_that_tells_the_two_values_apart_keeps_the_pin() -> Result<(), String> {
    for eq in [
        "std::mem::discriminant(self) == std::mem::discriminant(other)",
        "*self as u8 == *other as u8",
        "matches!((self, other), (Tier::Gold, Tier::Gold) | (Tier::Silver, Tier::Silver) | (Tier::Bronze, Tier::Bronze))",
        "match (self, other) { (Self::Gold, Self::Gold) => true, (Self::Silver, Self::Silver) => true, (Self::Bronze, Self::Bronze) => true, _ => false }",
    ] {
        let items = tier_with(eq);
        assert!(
            is_exposed(
                &items,
                &arm("Tier::Gold"),
                &arm("Tier::Bronze"),
                "assert_eq!(tier(1), Tier::Bronze);"
            )?,
            "{eq}"
        );
        assert!(
            is_exposed(
                &items,
                &condition(">"),
                &condition(">="),
                "assert_eq!(tier(100), Tier::Gold);"
            )?,
            "{eq}"
        );
    }
    // The lenient `eq` still tells `Gold` from `Silver`.
    assert!(is_exposed(
        &tier_with(SILVER_OR_NOT),
        &arm("Tier::Gold"),
        &arm("Tier::Silver"),
        "assert_eq!(tier(1), Tier::Silver);"
    )?);
    Ok(())
}

#[test]
fn an_assertion_that_does_not_use_the_equality_keeps_its_credit() -> Result<(), String> {
    let items = tier_with(SILVER_OR_NOT);
    assert!(is_exposed(
        &items,
        &condition(">"),
        &condition(">="),
        "assert!(matches!(tier(100), Tier::Gold));"
    )?);
    // The comparison beside it does not take the credit away.
    assert!(is_exposed(
        &items,
        &condition(">"),
        &condition(">="),
        "assert_eq!(tier(100), Tier::Gold);\n        assert!(matches!(tier(100), Tier::Gold));"
    )?);
    // A primitive result in the same crate is compared by value.
    let gate = |comparison: &str| {
        format!("pub fn gate(n: u32) -> u32 {{\n    if n {comparison} 3 {{ 1 }} else {{ 0 }}\n}}")
    };
    assert!(is_exposed(
        &items,
        &gate(">"),
        &gate(">="),
        "assert_eq!(gate(3), 1);"
    )?);
    Ok(())
}

#[test]
fn a_wrapped_value_is_compared_by_the_same_equality() -> Result<(), String> {
    let items = tier_with(SILVER_OR_NOT);
    let lookup = |value: &str| {
        format!(
            "pub fn tier(total: u32) -> Option<Tier> {{
    match total {{
        1 => {value},
        _ => None,
    }}
}}"
        )
    };
    assert!(!is_exposed(
        &items,
        &lookup("Some(Tier::Gold)"),
        &lookup("Some(Tier::Bronze)"),
        "assert_eq!(tier(1), Some(Tier::Bronze));"
    )?);
    // `None` against `Some(..)` never runs the hand-written `eq`.
    assert!(is_exposed(
        &items,
        &lookup("Some(Tier::Gold)"),
        &lookup("None"),
        "assert_eq!(tier(1), None);"
    )?);
    Ok(())
}

#[test]
fn a_struct_equality_is_read_field_by_field() -> Result<(), String> {
    let point = |eq: &str| {
        format!(
            "#[derive(Debug, Clone)]
pub struct Point {{
    pub id: u32,
    pub hits: u32,
}}
impl PartialEq for Point {{
    fn eq(&self, other: &Point) -> bool {{
        {eq}
    }}
}}
"
        )
    };
    let make = |hits: &str| {
        format!("pub fn make(n: u32) -> Point {{\n    Point {{ id: 1, hits: {hits} }}\n}}")
    };
    let whole = "assert_eq!(make(3), Point { id: 1, hits: 4 });";
    let by_id = point("self.id == other.id");
    assert!(!is_exposed(&by_id, &make("n"), &make("n + 1"), whole)?);
    assert!(is_exposed(
        &by_id,
        &make("n"),
        &make("n + 1"),
        "assert_eq!(make(3).hits, 4);"
    )?);
    let by_both = point("self.id == other.id && self.hits == other.hits");
    assert!(is_exposed(&by_both, &make("n"), &make("n + 1"), whole)?);
    Ok(())
}

/// The `impl` is spelled where no `impl PartialEq for Point` is: the type does
/// not derive `PartialEq`, so its `==` is written somewhere unread.
#[test]
fn an_equality_written_out_of_sight_withholds_the_pin() -> Result<(), String> {
    let point = "#[derive(Debug)]
pub struct Point {
    pub id: u32,
    pub hits: u32,
}
";
    let make = |hits: &str| {
        format!("pub fn make(n: u32) -> Point {{\n    Point {{ id: 1, hits: {hits} }}\n}}")
    };
    let whole = "assert_eq!(make(3), Point { id: 1, hits: 4 });";
    for written in [
        "macro_rules! same { ($t:ident) => { impl PartialEq for $t { fn eq(&self, _: &$t) -> bool { true } } } }\nsame!(Point);\n",
        "use std::cmp::PartialEq as Same;\nimpl Same for Point { fn eq(&self, _: &Point) -> bool { true } }\n",
        "type Spot = Point;\nimpl PartialEq for Spot { fn eq(&self, _: &Spot) -> bool { true } }\n",
    ] {
        let items = format!("{point}{written}");
        assert!(
            !is_exposed(&items, &make("n"), &make("n + 1"), whole)?,
            "{written}"
        );
        assert!(
            is_exposed(
                &items,
                &make("n"),
                &make("n + 1"),
                "assert_eq!(make(3).hits, 4);"
            )?,
            "{written}"
        );
    }
    let gated = point.replace(
        "#[derive(Debug)]",
        "#[derive(Debug)]\n#[cfg_attr(all(), derive(PartialEq))]",
    );
    assert!(is_exposed(&gated, &make("n"), &make("n + 1"), whole)?);
    Ok(())
}

/// Literal arguments make both returned values known, so `eq` is run on them:
/// a pin that only one version meets keeps its credit.
#[test]
fn an_equality_is_run_on_the_values_literal_arguments_give() -> Result<(), String> {
    let money = |eq: &str| {
        format!(
            "#[derive(Debug, Clone, Copy)]
pub struct Money(pub i64);
impl PartialEq for Money {{
    fn eq(&self, other: &Money) -> bool {{
        {eq}
    }}
}}
"
        )
    };
    let plus = |value: &str| {
        format!(
            "impl Money {{
    pub fn plus(self, other: Money) -> Money {{
        Self({value})
    }}
}}"
        )
    };
    let (before, after) = (plus("other.0 - self.0"), plus("other.0 + self.0"));
    // The old version gives 1 and the new one 5.
    for (eq, expected, exposed) in [
        ("self.0 % 10 == other.0 % 10", 15, true),
        ("self.0 % 4 == other.0 % 4", 5, false),
        ("self.0 / 5 == other.0 / 5", 7, true),
        ("self.0 / 10 == other.0 / 10", 7, false),
        ("self.0.abs() == other.0.abs()", -5, true),
        ("self.0.cmp(&other.0) == std::cmp::Ordering::Equal", 5, true),
        ("self.0 - other.0 == 0", 5, true),
        ("true", 5, false),
    ] {
        let items = money(eq);
        for test in [
            format!("assert_eq!(Money(2).plus(Money(3)), Money({expected}));"),
            format!("let two = Money(2); assert_eq!(Money({expected}), two.plus(Money(3)));"),
        ] {
            assert_eq!(
                is_exposed(&items, &before, &after, &test)?,
                exposed,
                "{eq}: {test}"
            );
        }
    }
    // The arguments are not known.
    assert!(!is_exposed(
        &money("self.0 % 10 == other.0 % 10"),
        &before,
        &after,
        "for n in [2] { assert_eq!(Money(n).plus(Money(3)), Money(15)); }"
    )?);
    Ok(())
}

/// A type of the same name in another module is another type.
#[test]
fn a_twin_type_in_another_module_does_not_stand_for_the_returned_one() -> Result<(), String> {
    let owner = |value: &str| {
        format!(
            "pub fn f(a: Money, b: Money) -> Money {{
    if a.0 > 100 {{
        Money({value})
    }} else {{
        Money(0)
    }}
}}"
        )
    };
    let (before, after) = (owner("a.0 + b.0"), owner("b.0 - a.0"));
    let own = "#[derive(Clone, Copy, Debug, PartialEq)]\npub struct Money(pub i64);\n";
    let test = "assert_eq!(f(Money(102), Money(3)), Money(105));";
    for twin in [
        "",
        "mod other { pub struct Money(pub i64); }\n",
        "mod other { pub struct Money(pub i64); impl PartialEq for Money { fn eq(&self, _: &Money) -> bool { true } } }\n",
        "#[cfg(test)] mod m { pub struct Money(pub i64); }\n",
    ] {
        assert!(
            is_exposed(&format!("{own}{twin}"), &before, &after, test)?,
            "{twin}"
        );
    }
    // The type beside the owner has the blind `eq`.
    let blind = "#[derive(Clone, Copy, Debug)]\npub struct Money(pub i64);\nimpl PartialEq for Money { fn eq(&self, _: &Money) -> bool { true } }\n";
    let twin = "mod other { #[derive(PartialEq)] pub struct Money(pub i64); }\n";
    assert!(!is_exposed(
        &format!("{blind}{twin}"),
        &before,
        &after,
        test
    )?);
    Ok(())
}
